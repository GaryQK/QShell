//! Read-only probes. Never elevate or reset the file browser's channel.
use crate::{docker, sftp, ssh::client::Connection};
use std::{collections::BTreeMap, time::Duration};
use tokio::time::timeout;

#[derive(serde::Serialize)]
pub struct Report {
    checks: BTreeMap<String, bool>,
    sftp: String,
    nas: Storage,
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Storage {
    raid_readable: bool,
    model: String,
    version: String,
    build: String,
    volumes: Vec<Volume>,
    arrays: Vec<Array>,
}

#[derive(serde::Serialize)]
struct Volume {
    mount: String,
    total: u64,
    used: u64,
    free: u64,
    percent: u8,
}

#[derive(Default, serde::Serialize)]
struct Array {
    name: String,
    level: String,
    state: String,
    members: String,
    operation: String,
    progress: Option<f32>,
}

impl Storage {
    fn parse(&mut self, line: &str) {
        let Some((key, raw)) = line.split_once(':') else {
            return;
        };
        let value = raw.trim();
        match key {
            "raid" => self.raid_readable = value == "ok",
            "Model" => self.model = value.chars().take(80).collect(),
            "productversion" => self.version = value.chars().take(32).collect(),
            "buildnumber" => self.build = value.chars().take(32).collect(),
            "volume" => {
                if let Some(volume) = Volume::parse(value) {
                    self.volumes.push(volume);
                }
            }
            "md" => {
                if let Some((name, body)) =
                    value.split_once(':').filter(|_| value.starts_with("md"))
                {
                    let name = name.trim();
                    if !name
                        .strip_prefix("md")
                        .is_some_and(|id| id.parse::<u32>().is_ok())
                    {
                        return;
                    }
                    let mut words = body.split_whitespace();
                    let state = match words.next() {
                        Some("active") => "active",
                        Some("inactive") => "inactive",
                        _ => "unknown",
                    };
                    let level = words
                        .find(|s| s.starts_with("raid") || *s == "linear")
                        .unwrap_or("");
                    self.arrays.push(Array {
                        name: name.to_owned(),
                        level: level.chars().take(16).collect(),
                        state: state.into(),
                        ..Default::default()
                    });
                } else if let Some(array) = self.arrays.last_mut() {
                    array.parse_detail(value);
                }
            }
            _ => {}
        }
    }
}

impl Volume {
    fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split_whitespace();
        let mount = fields.next()?;
        mount.strip_prefix("/volume")?.parse::<u32>().ok()?;
        let mut bytes = || fields.next()?.parse::<u64>().ok()?.checked_mul(1024);
        let total = bytes()?;
        let used = bytes()?;
        let free = bytes()?;
        let percent = fields.next()?.strip_suffix('%')?.parse::<u8>().ok()?;
        if total == 0 || used > total || free > total || percent > 100 {
            return None;
        }
        Some(Self {
            mount: mount.to_owned(),
            total,
            used,
            free,
            percent,
        })
    }
}

impl Array {
    fn parse_detail(&mut self, line: &str) {
        for word in line.split_whitespace() {
            if let Some(mask) = word.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                if !mask.is_empty()
                    && mask.len() <= 128
                    && mask.bytes().all(|b| matches!(b, b'U' | b'_'))
                {
                    self.members = mask.into();
                    if self.state == "active" {
                        self.state = if mask.contains('_') {
                            "degraded"
                        } else {
                            "online"
                        }
                        .into();
                    }
                }
            }
            if matches!(word, "recovery" | "resync" | "check" | "repair" | "reshape") {
                self.operation = word.into();
            }
            if let Some(percent) = word.strip_suffix('%').and_then(|v| v.parse::<f32>().ok()) {
                if (0.0..=100.0).contains(&percent) {
                    self.progress = Some(percent);
                }
            }
        }
    }
}

const SCRIPT: &str = r#"
echo 'ok:shell'
[ -r /proc/stat ] && echo 'ok:metrics'
[ -d /run/systemd/system ] && command -v systemctl >/dev/null && echo 'ok:systemd'
command -v crontab >/dev/null && echo 'ok:crontab'
command -v sudo >/dev/null && echo 'ok:sudo'
command -v docker >/dev/null && echo 'ok:docker'
$COMPOSE version >/dev/null 2>&1 && echo 'ok:compose'
[ -x /usr/syno/bin/synoschedtask ] || [ -x /usr/syno/sbin/synoschedtask ] && echo 'ok:scheduler'
"#;

// Lightweight refresh for the open diagnostics page. No Docker, SFTP,
// SMART, inventory or sudo probes are started by the timer.
const STORAGE: &str = r#"
PATH=/usr/syno/bin:/usr/syno/sbin:/usr/sbin:/usr/bin:/sbin:/bin
export PATH LC_ALL=C
if [ -r /etc.defaults/VERSION ] && [ -d /usr/syno ]; then
  echo 'ok:dsm'
  [ ! -r /proc/sys/kernel/syno_hw_version ] || echo "nas:Model: $(cat /proc/sys/kernel/syno_hw_version)"
  awk -F= '$1=="productversion" || $1=="buildnumber" {gsub(/\042/,"",$2);print "nas:"$1": "$2}' /etc.defaults/VERSION
  { df -kPl 2>/dev/null || df -kP; } 2>/dev/null | awk '$NF ~ /^\/volume[0-9]+$/ {print "nas:volume:" $NF, $(NF-4), $(NF-3), $(NF-2), $(NF-1)}'
  [ -r /proc/mdstat ] && awk '/^md[0-9]+ *:/ {inarray=1} /^[^ \t]/ && !/^md[0-9]+ *:/ {inarray=0} inarray {print "nas:md:" $0}' /proc/mdstat && echo nas:raid:ok
fi
exit 0
"#;

pub async fn storage(connection: &Connection) -> crate::error::Result<Storage> {
    use crate::error::Error;
    let out = timeout(Duration::from_secs(10), connection.exec(STORAGE))
        .await
        .map_err(|_| Error::Timeout)??;
    parse_storage(&super::checked(out)?)
}
fn parse_storage(output: &str) -> crate::error::Result<Storage> {
    let mut storage = Storage::default();
    let mut dsm = false;
    for line in output.lines().take(512) {
        if line == "ok:dsm" {
            dsm = true;
        }
        if let Some(value) = line.strip_prefix("nas:") {
            storage.parse(value);
        }
    }
    if !dsm {
        return Err(crate::error::Error::Unsupported("DSM"));
    }
    Ok(storage)
}

pub async fn inspect(connection: &Connection) -> Report {
    let shell = docker::script(&format!("{SCRIPT}\n{STORAGE}"));
    let (output, files) = tokio::join!(
        timeout(Duration::from_secs(10), connection.exec(&shell)),
        timeout(Duration::from_secs(18), async {
            let channel = connection.open_session().await?;
            let ftp = sftp::start_subsystem(channel, "sftp").await?;
            ftp.read_dir("/").await?;
            Ok::<_, crate::error::Error>(())
        })
    );
    let mut checks = BTreeMap::from([("ssh".into(), true)]);
    let mut nas = Storage::default();
    if let Ok(Ok(out)) = output {
        for line in String::from_utf8_lossy(&out.stdout).lines().take(512) {
            if let Some(name) = line.strip_prefix("ok:") {
                checks.insert(name.into(), true);
            }
            if let Some(value) = line.strip_prefix("nas:") {
                nas.parse(value);
            }
        }
    }
    let status = match files {
        Ok(Ok(())) => "ok",
        Ok(Err(e)) => e.code(),
        Err(_) => "sftp_timeout",
    };
    Report {
        checks,
        sftp: status.into(),
        nas,
    }
}

/// Run the production df and mdstat filters against a synthetic DSM over SSH.
#[cfg(test)]
pub(crate) async fn test_script(connection: &Connection) {
    let script = STORAGE
        .replace(
            "if [ -r /etc.defaults/VERSION ] && [ -d /usr/syno ]; then",
            r#"
df() { echo '/dev/mapper/vg1 1000 950 50 95% /volume1'; echo '/dev/md0 400 300 100 75% /'; }
if true; then"#,
        )
        .replace("/etc.defaults/VERSION", "/dev/null")
        .replace("/proc/sys/kernel/syno_hw_version", "/__qshell_missing__")
        .replace("[ -r /proc/mdstat ] && ", "")
        .replace(
            " /proc/mdstat && echo nas:raid:ok",
            r#" <<'EOF' && echo nas:raid:ok
Personalities : [raid1] [raid5]
md2 : active raid5 sata1p3[0] sata2p3[1]
      100 blocks [3/2] [UU_]
      [==>...] recovery = 23.1% (23/100) finish=00:00:05
md3 : inactive sata3p3[1]
unused devices: <none>
EOF"#,
        );
    let raw = super::checked(connection.exec(&script).await.unwrap()).unwrap();
    let s = parse_storage(&raw).unwrap();
    assert!(s.raid_readable);
    assert_eq!(s.volumes.len(), 1);
    assert_eq!(s.volumes[0].percent, 95);
    assert_eq!(s.arrays.len(), 2);
    assert_eq!(s.arrays[0].state, "degraded");
    assert_eq!(s.arrays[0].progress, Some(23.1));
    assert_eq!(s.arrays[1].state, "inactive");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_refresh_requires_dsm_and_distinguishes_missing_raid() {
        assert!(parse_storage("nas:raid:ok").is_err());
        assert!(!parse_storage("ok:dsm").unwrap().raid_readable);
        let storage =
            parse_storage("ok:dsm\nnas:md:md2 : active raid5\nnas:md: [3/2] [U_U]\nnas:raid:ok")
                .unwrap();
        assert!(storage.raid_readable);
        assert_eq!(storage.arrays[0].state, "degraded");
        assert!(!STORAGE.contains("smartctl") && !STORAGE.contains("sudo"));
    }
    #[test]
    fn synology_storage_separates_capacity_and_member_health() {
        let mut s = Storage::default();
        for line in [
            "Model: DS920+",
            "productversion: 7.2",
            "buildnumber: 1234",
            "volume:/volume1 1000 890 90 91%",
            "volume:/volume2 0 0 0 0%",
            "volume:/tmp 10 5 5 50%",
            "md:md0 : active raid1 sata1p1[0] sata2p1[1]",
            "md: 2490176 blocks [2/2] [UU]",
            "md:md2 : active raid5 sata1p3[0] sata2p3[1]",
            "md: 100 blocks [3/2] [UU_]",
            "md: [=>........] recovery = 12.5% (125/1000) finish=00:30:00",
            "md:md3 : inactive sata4p1[0]",
            "md:md4 : active raid0 sata5p3[0]",
        ] {
            s.parse(line);
        }
        assert_eq!(s.model, "DS920+");
        assert_eq!(s.volumes.len(), 1);
        assert_eq!((s.volumes[0].free, s.volumes[0].percent), (90 * 1024, 91));
        assert_eq!(s.arrays[0].state, "online");
        assert_eq!(s.arrays[1].state, "degraded");
        assert_eq!(s.arrays[1].progress, Some(12.5));
        assert_eq!(s.arrays[1].operation, "recovery");
        assert_eq!(s.arrays[2].state, "inactive");
        assert_eq!(s.arrays[3].state, "active");
    }
}
