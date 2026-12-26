//! Live metrics read from `/proc` over a single long-running channel.

use std::{collections::HashMap, sync::Arc, time::Instant};

use russh::ChannelMsg;
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{
    error::{Error, Result},
    sftp::transfer::quote,
    ssh::client::Connection,
};

/// Plain POSIX shell, so it also runs on BusyBox. The loop ends by itself when
/// the channel closes, because `echo` then fails.
const SCRIPT: &str = r#"export LC_ALL=C
[ -r /proc/stat ] || exit 3
echo "@host $(cat /proc/sys/kernel/hostname)"
echo "@kernel $(uname -srm)"
echo "@os $(. /etc/os-release 2>/dev/null; echo "$PRETTY_NAME")"
while :; do
echo @stat; grep '^cpu' /proc/stat
echo @mem; cat /proc/meminfo
echo @load; cat /proc/loadavg /proc/uptime
echo @net; cat /proc/net/dev
echo @io
awk '$3 ~ /^(sd[a-z]+|vd[a-z]+|nvme[0-9]+n[0-9]+|mmcblk[0-9]+|sata[0-9]+)$/ {print $3,$6,$10}' /proc/diskstats 2>/dev/null
echo @temp
for zone in /sys/class/thermal/thermal_zone*; do
  [ -r "$zone/type" ] || continue
  case "$(cat "$zone/type")" in x86_pkg_temp|cpu*|CPU*) cat "$zone/temp" 2>/dev/null;; esac
done
if [ -r /proc/net/tcp ]; then
  echo @tcp
  cat /proc/net/tcp /proc/net/tcp6 2>/dev/null | awk '$4=="01"{e++} $4=="0A"{l++} $4=="06"{w++} END{print e+0,l+0,w+0}'
fi
echo @proc
# Keep only the name (not arguments), CPU ticks and process start time.
cat /proc/[0-9]*/stat 2>/dev/null | awk '{
  pid=$1; sub(/^[0-9]+ \(/, ""); end=match($0,/\) [A-Za-z] /); if (!end) next
  name=substr($0,1,end-1); $0=substr($0,end+2); if (NF>=20) print pid,$20,$12+$13,name
}'
echo @disk; { df -kPl 2>/dev/null || df -kP; } 2>/dev/null
echo @end || exit
sleep 2
done"#;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Disk {
    pub mount: String,
    pub used: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotProcess {
    pub pid: u32,
    pub name: String,
    pub cpu: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub host: String,
    pub os: String,
    pub kernel: String,
    pub uptime: u64,
    /// Percentages from 0 to 100; zero until two readings exist.
    pub cpu: f64,
    pub cores: Vec<f64>,
    pub load: [f64; 3],
    pub mem_used: u64,
    pub mem_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    /// Bytes per second.
    pub rx: f64,
    pub tx: f64,
    pub temperature: Option<f64>,
    pub io: Option<[f64; 2]>,
    pub interfaces: std::collections::BTreeMap<String, [f64; 2]>,
    pub rx_total: u64,
    pub tx_total: u64,
    /// Established, listening, time-wait; unavailable on restricted systems.
    pub tcp: Option<[u64; 3]>,
    pub top: Vec<HotProcess>,
    pub disks: Vec<Disk>,
}

/// A pooled login can predate an edit to a saved endpoint. Do not label
/// samples from the old machine as belonging to the new one.
pub fn check_peer(db: &crate::db::Db, target: &str, peer: &crate::ssh::client::Peer) -> Result<()> {
    if target.starts_with("quick:") { return Ok(()); }
    let host = crate::hosts::get(db, target)?;
    if host.address != peer.address || host.port != peer.port || host.username != peer.username {
        return Err(Error::MonitorChanged);
    }
    Ok(())
}

#[derive(Default)]
struct Reader {
    section: String,
    sample: Sample,
    /// Busy and total ticks for the summary line and each core.
    cpu: Vec<(u64, u64)>,
    last_cpu: Vec<(u64, u64)>,
    net: (u64, u64),
    devices: HashMap<String, [u64; 2]>,
    previous_devices: HashMap<String, [u64; 2]>,
    last_net: Option<(Instant, (u64, u64))>,
    /// Key by (PID, start time) so a recycled PID never inherits another process’s ticks.
    processes: HashMap<(u32, u64), (u64, String)>,
    last_ticks: HashMap<(u32, u64), u64>,
    memory: HashMap<String, u64>,
}

fn numbers(text: &str) -> Vec<u64> {
    text.split_whitespace().filter_map(|v| v.parse().ok()).collect()
}

/// Virtual interfaces would count the same traffic twice.
fn is_physical(name: &str) -> bool {
    !["lo", "docker", "br-", "veth", "virbr", "tun", "tap", "cni", "flannel", "cali", "bond", "team"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

impl Reader {
    /// Returns a sample whenever a round of readings is complete.
    fn line(&mut self, line: &str, now: Instant) -> Option<Sample> {
        if let Some(marker) = line.strip_prefix('@') {
            let (name, value) = marker.split_once(' ').unwrap_or((marker, ""));
            match name {
                "host" => self.sample.host = value.trim().into(),
                "kernel" => self.sample.kernel = value.trim().into(),
                "os" => self.sample.os = value.trim().into(),
                "end" => return Some(self.finish(now)),
                _ => self.section = name.into(),
            }
            return None;
        }
        match self.section.as_str() {
            "stat" => {
                let ticks = numbers(line.split_once(' ')?.1);
                // user nice system idle iowait irq softirq steal; guest time is
                // already part of user time.
                let ticks = &ticks[..ticks.len().min(8)];
                let total: u64 = ticks.iter().sum();
                let idle: u64 = ticks.iter().skip(3).take(2).sum();
                self.cpu.push((total - idle, total));
            }
            "mem" => {
                let (key, value) = line.split_once(':')?;
                self.memory.insert(key.into(), numbers(value).first()? * 1024);
            }
            "load" => {
                let values: Vec<f64> =
                    line.split_whitespace().filter_map(|v| v.parse().ok()).collect();
                if line.contains('/') {
                    if let [a, b, c, ..] = values[..] {
                        self.sample.load = [a, b, c];
                    }
                } else {
                    self.sample.uptime = *values.first()? as u64;
                }
            }
            "net" => {
                let (name, value) = line.split_once(':')?;
                let values = numbers(value);
                if values.len() >= 9 && name.trim() != "lo" {
                    self.devices.insert(format!("net:{}",name.trim()), [values[0],values[8]]);
                }
                if is_physical(name.trim()) && values.len() >= 9 {
                    self.net.0 += values[0];
                    self.net.1 += values[8];
                }
            }
            "temp" => {
                let value = line.trim().parse::<f64>().ok()? / 1000.0;
                if (-50.0..=160.0).contains(&value) {
                    self.sample.temperature = Some(self.sample.temperature.unwrap_or(value).max(value));
                }
            }
            "io" => {
                let (disk, counters) = line.split_once(' ')?;
                self.devices.insert(disk.into(), numbers(counters).try_into().ok()?);
            }
            "tcp" => self.sample.tcp = numbers(line).try_into().ok(),
            "proc" => {
                let mut fields = line.splitn(4, ' ');
                let pid = fields.next()?.parse().ok()?;
                let start = fields.next()?.parse().ok()?;
                let ticks = fields.next()?.parse().ok()?;
                self.processes.insert((pid, start), (ticks, fields.next()?.to_owned()));
            }
            "disk" => {
                let fields: Vec<&str> = line.split_whitespace().collect();
                let [device, total, used, _, _, mount @ ..] = &fields[..] else { return None };
                let mount = mount.join(" ");
                let real = device.starts_with('/') || mount == "/";
                let bind = mount.starts_with("/etc/") || mount.starts_with("/snap/");
                if let (true, false, Ok(total), Ok(used)) =
                    (real, bind, total.parse::<u64>(), used.parse::<u64>())
                {
                    let disk = Disk { mount, used: used * 1024, total: total * 1024 };
                    if disk.total > 0 {
                        self.sample.disks.push(disk);
                    }
                }
            }
            _ => {}
        }
        None
    }

    /// Convert cumulative counters to interval values at the end of each round.
    /// The first round establishes a baseline; it cannot report rates or rank processes.
    fn finish(&mut self, now: Instant) -> Sample {
        let cpu = std::mem::take(&mut self.cpu);
        let usage: Vec<f64> = cpu
            .iter()
            .zip(&self.last_cpu)
            .map(|(new, old)| {
                let total = new.1.saturating_sub(old.1);
                let busy = new.0.saturating_sub(old.0);
                if total == 0 { 0.0 } else { (busy as f64 / total as f64 * 100.0).min(100.0) }
            })
            .collect();
        self.sample.cpu = usage.first().copied().unwrap_or(0.0);
        self.sample.cores = usage.into_iter().skip(1).collect();
        // Normalize by ticks per core, not wall time or a guessed CLK_TCK.
        let elapsed = cpu.first().zip(self.last_cpu.first())
            .map_or(0, |(new, old)| new.1.saturating_sub(old.1));
        let mut top = Vec::new();
        let mut previous = HashMap::new();
        for (key, (ticks, name)) in self.processes.drain() {
            previous.insert(key, ticks);
            if let Some(last) = self.last_ticks.get(&key).filter(|_| elapsed > 0) {
                let cpu = ticks.saturating_sub(*last) as f64 * self.sample.cores.len().max(1) as f64
                    * 100.0 / elapsed as f64;
                top.push(HotProcess { pid: key.0, name, cpu });
            }
        }
        top.sort_unstable_by(|a, b| b.cpu.total_cmp(&a.cpu).then(a.pid.cmp(&b.pid)));
        top.truncate(5);
        self.sample.top = top;
        self.last_ticks = previous;
        self.last_cpu = cpu;

        let get = |key: &str| self.memory.get(key).copied();
        self.sample.mem_total = get("MemTotal").unwrap_or(0);
        // Kernels before 3.14 do not report MemAvailable.
        let free = get("MemAvailable").unwrap_or_else(|| {
            ["MemFree", "Buffers", "Cached"].iter().filter_map(|k| get(k)).sum()
        });
        self.sample.mem_used = self.sample.mem_total.saturating_sub(free);
        self.sample.swap_total = get("SwapTotal").unwrap_or(0);
        self.sample.swap_used =
            self.sample.swap_total.saturating_sub(get("SwapFree").unwrap_or(0));

        let net = std::mem::take(&mut self.net);
        if let Some((at, last)) = self.last_net {
            // SSH latency and remote collection time add to the sleep interval.
            let seconds = now.duration_since(at).as_secs_f64().max(0.001);
            // Compare only matching devices: hot-plugging must not produce a spike.
            for (device, counters) in &self.devices {
                let Some(prev) = self.previous_devices.get(device) else { continue };
                let rate = [0,1].map(|i| counters[i].saturating_sub(prev[i]) as f64 / seconds);
                if let Some(name) = device.strip_prefix("net:") {
                    self.sample.interfaces.insert(name.into(),rate);
                } else {
                    let io = self.sample.io.get_or_insert([0.0;2]);
                    for i in 0..2 { io[i] += rate[i] * 512.0; }
                }
            }
            self.sample.rx = net.0.saturating_sub(last.0) as f64 / seconds;
            self.sample.tx = net.1.saturating_sub(last.1) as f64 / seconds;
        }
        self.sample.rx_total = net.0;
        self.sample.tx_total = net.1;
        self.last_net = Some((now, net));

        let mut sample = self.sample.clone();
        self.previous_devices = std::mem::take(&mut self.devices);
        self.sample.temperature = None;
        self.sample.io = None;
        self.sample.interfaces.clear();
        self.sample.tcp = None;
        // The same device can be mounted in several places.
        sample.disks.sort_by_key(|d| d.mount.len());
        let mut seen = vec![];
        sample.disks.retain(|d| {
            let key = (d.used, d.total);
            !seen.contains(&key) && {
                seen.push(key);
                true
            }
        });
        self.sample.disks.clear();
        sample
    }
}

/// Runs until cancelled, the connection drops, or the panel closes.
pub async fn watch(
    _connection: Arc<Connection>,
    mut channel: russh::Channel<russh::client::Msg>,
    cancel: CancellationToken,
    mut report: impl FnMut(Sample) -> bool + Send,
) -> Result<()> {
    channel.exec(true, format!("sh -c {}", quote(SCRIPT))).await?;
    let mut reader = Reader::default();
    let mut buffer = Vec::new();
    loop {
        let message = tokio::select! {
            message = channel.wait() => message,
            () = cancel.cancelled() => {
                let _ = channel.close().await;
                return Ok(());
            }
        };
        match message {
            Some(ChannelMsg::Data { data }) => {
                if buffer.len() + data.len() > 4 * 1024 * 1024 {
                    let _ = channel.close().await;
                    return Err(Error::Ssh("the server sent an endless line".into()));
                }
                buffer.extend_from_slice(&data);
                while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = buffer.drain(..=end).collect();
                    let line = String::from_utf8_lossy(&line);
                    if let Some(sample) = reader.line(line.trim_end(), Instant::now()) {
                        if !report(sample) {
                            let _ = channel.close().await;
                            return Ok(());
                        }
                    }
                }
            }
            Some(ChannelMsg::ExitStatus { exit_status: 3 }) => {
                return Err(Error::Unsupported("/proc"));
            }
            Some(_) => {}
            None => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn pooled_login_must_match_the_current_monitor_target() {
        let db = crate::db::Db::in_memory();
        db.conn().execute("INSERT INTO hosts(id,name,address,port,username,auth,created_at,updated_at) VALUES('id','NAS','nas',22,'me','ask',1,1)", []).unwrap();
        let peer = crate::ssh::client::Peer {
            address: "nas".into(), port: 22, username: "me".into(), fingerprint: "key".into(),
        };
        check_peer(&db, "id", &peer).unwrap();
        check_peer(&db, "quick:session", &peer).unwrap();
        db.conn().execute("UPDATE hosts SET username='another'", []).unwrap();
        assert!(matches!(check_peer(&db, "id", &peer), Err(Error::MonitorChanged)));
    }

    #[test]
    fn top_processes_use_interval_ticks_and_ignore_recycled_pids() {
        let mut reader = Reader::default();
        let at = Instant::now();
        for line in ["@stat", "cpu 10 0 0 90", "@proc", "7 1 9 old", "8 2 5 ssh worker", "@end",
                     "@stat", "cpu 60 0 0 140", "@proc", "7 3 90 new", "8 2 30 ssh worker", "@tcp", "12 3 4"] {
            reader.line(line, at);
        }
        let sample = reader.line("@end", at).unwrap();
        assert_eq!(sample.tcp, Some([12, 3, 4]));
        assert_eq!(sample.top, [HotProcess { pid: 8, name: "ssh worker".into(), cpu: 25.0 }]);
    }

    #[test]
    fn device_samples_need_two_rounds_and_reset_when_missing() {
        let mut reader = Reader::default();
        let start = Instant::now();
        for line in ["@io", "sda 10 20", "@net", " eth0: 1 0 0 0 0 0 0 0 50", "@end", "@temp", "43000", "@io", "sda 20 28", "sdb 8000 9000", "@net", " eth0: 11 0 0 0 0 0 0 0 30"] {
            reader.line(line,start);
        }
        let sample=reader.finish(start+Duration::from_secs(2));
        assert_eq!(sample.temperature,Some(43.0));
        assert_eq!(sample.io,Some([2560.0,2048.0]));
        assert_eq!(sample.interfaces["eth0"],[5.0,0.0]);
        let next=reader.finish(start+Duration::from_secs(4));
        assert!(next.temperature.is_none() && next.io.is_none() && next.interfaces.is_empty());
    }

    #[test]
    fn computes_usage_from_two_rounds() {
        let mut reader = Reader::default();
        let start = Instant::now();
        let round = |cpu: &str, rx: u64| {
            format!(
                "@host web\n@stat\ncpu  {cpu}\ncpu0 {cpu}\n@mem\nMemTotal: 1000 kB\n\
                 MemAvailable: 250 kB\nSwapTotal: 10 kB\nSwapFree: 4 kB\n@load\n\
                 0.50 0.25 0.10 1/200 999\n3600.55 100.0\n@net\n eth0: {rx} 0 0 0 0 0 0 0 500 0\n\
                 veth1: 9999 0 0 0 0 0 0 0 9999 0\n@disk\n\
                 Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                 /dev/sda1 100 40 60 40% /\n/dev/sda1 100 40 60 40% /var/lib/x\n\
                 tmpfs 50 1 49 2% /run\n/dev/sdb1 200 10 190 5% /my data\n@end"
            )
        };
        let feed = |reader: &mut Reader, text: String, at: Instant| {
            text.lines().filter_map(|l| reader.line(l, at)).next().unwrap()
        };
        let first = feed(&mut reader, round("100 0 100 800 0 0 0 0 50 0", 1000), start);
        assert_eq!((first.cpu, first.rx), (0.0, 0.0));
        let second = feed(
            &mut reader,
            round("150 0 125 870 5 0 0 0 99 0", 5000),
            start + Duration::from_secs(2),
        );
        assert_eq!((second.cpu, second.cores.as_slice()), (50.0, [50.0].as_slice()));
        assert_eq!((second.rx_total, second.tx_total), (5000, 500));
        assert_eq!((second.rx, second.tx), (2000.0, 0.0));
        assert_eq!((second.mem_used, second.mem_total), (750 * 1024, 1000 * 1024));
        assert_eq!((second.swap_used, second.uptime), (6 * 1024, 3600));
        assert_eq!(second.load, [0.5, 0.25, 0.1]);
        let mounts: Vec<_> = second.disks.iter().map(|d| d.mount.as_str()).collect();
        assert_eq!(mounts, ["/", "/my data"]);
    }
}
