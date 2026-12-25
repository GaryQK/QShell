//! Read-only DSM inventory. LVM groups are not DSM pool IDs or health reports.
use crate::{
    error::{Error, Result},
    ssh::client::Connection,
};
use serde::Serialize;
use std::{collections::BTreeMap, time::Duration};

#[derive(Default, Serialize)]
pub struct Inventory {
    sources: BTreeMap<String, String>,
    groups: Vec<Group>,
    shares: Vec<Share>,
    packages: BTreeMap<String, String>,
    truncated: bool,
}
#[derive(Serialize)]
struct Group {
    name: String,
    total: u64,
    free: u64,
    arrays: Vec<String>,
}
#[derive(Serialize)]
struct Share {
    name: String,
    path: String,
}

// Do not source package INFO, execute package hooks or return Samba settings.
// Only emit section names with explicit volume paths and loaded pkgctl units.
const SCRIPT: &str = r#"
PATH=/usr/syno/bin:/usr/syno/sbin:/usr/sbin:/usr/bin:/sbin:/bin
export PATH LC_ALL=C
[ -d /usr/syno ] && [ -r /etc.defaults/VERSION ] || exit 0
# The status is about the probe only, never a health verdict. Send a fixed
# trailer through awk so an unavailable tool is distinct from an empty list.
if command -v vgs >/dev/null 2>&1; then set -- vgs
elif command -v lvm >/dev/null 2>&1; then set -- lvm vgs
else set --; fi
if [ "$#" -eq 0 ]; then printf 'probe\tlvm\tmissing\n'
else
  { "$@" --readonly --units b --nosuffix --noheadings --separator : -o vg_name,vg_size,vg_free 2>/dev/null && echo ':ok' || echo ':failed'; } |
    awk -F: 'NF==2 && $1=="" {print "probe\tlvm\t" $2; next}
      NF==3 && NR<=65 && length($0)<256 {gsub(/ /, ""); print "vg\t" $1 "\t" $2 "\t" $3}'
fi
# Only report direct md physical volumes. Never infer a DSM pool number
# from a VG suffix, or associate unrelated arrays by device order.
if command -v pvs >/dev/null 2>&1; then set -- pvs
elif command -v lvm >/dev/null 2>&1; then set -- lvm pvs
else set --; fi
if [ "$#" -eq 0 ]; then printf 'probe\tpvs\tmissing\n'
else
  { "$@" --readonly --noheadings --separator : -o vg_name,pv_name 2>/dev/null && echo ':ok' || echo ':failed'; } |
    awk -F: 'NF==2 && $1=="" && ($2=="ok" || $2=="failed") {print "probe\tpvs\t" $2; next}
      NF==2 && NR<=129 && length($0)<256 {gsub(/ /, ""); if ($2 ~ /^\/dev\/md[0-9]+$/) print "pv\t" $1 "\t" substr($2,6)}'
fi
readable=0; blocked=0
for f in /etc/samba/smb.share.conf /etc/samba/smb.conf; do
  [ -f "$f" ] || continue
  if [ ! -r "$f" ]; then blocked=1; continue; fi
  awk '
    /^[[:space:]]*\[/ {name=""}
    /^[[:space:]]*\[[^]]+\][[:space:]]*$/ {
      name=$0; sub(/^[[:space:]]*\[/,"",name); sub(/\][[:space:]]*$/,"",name);
      if (tolower(name) ~ /^(global|homes|printers)$/) name=""; next
    }
    name!="" && tolower($0) ~ /^[[:space:]]*path[[:space:]]*=/ {
      sub(/^[^=]*=[[:space:]]*/,""); sub(/[[:space:]]*$/,""); gsub(/^"|"$/,"");
      if ($0 ~ /^\/volume(USB|SATA)?[0-9]+\// && length(name)<=256 && length($0)<=1024 && name !~ /[[:cntrl:]]/ && $0 !~ /[[:cntrl:]]/) {
        print "share\t" name "\t" $0; if (++n>256) exit
      }
      name=""
    }' "$f" 2>/dev/null
  if [ "$?" -eq 0 ]; then readable=1; else blocked=1; fi
done
case "$readable:$blocked" in
  1:0) smb=ok;; 1:1) smb=partial;; 0:1) smb=unreadable;; *) smb=missing;;
esac
printf 'probe\tsmb\t%s\n' "$smb"
if [ ! -d /var/packages ]; then printf 'probe\tpackages\tmissing\n'
elif [ ! -r /var/packages ] || [ ! -x /var/packages ]; then printf 'probe\tpackages\tunreadable\n'
else
  printf 'probe\tpackages\tok\n'
  n=0
  for info in /var/packages/*/INFO; do
    [ -f "$info" ] || continue
    dir=${info%/INFO}; name=${dir##*/}
    case "$name" in ''|*[!A-Za-z0-9_.-]*) continue;; esac
    printf 'pkg\t%s\tunknown\n' "$name"
    n=$((n+1)); [ "$n" -le 256 ] || break
  done
fi
if ! command -v systemctl >/dev/null 2>&1; then printf 'probe\tunits\tmissing\n'
else
  { systemctl list-units --all --plain --no-legend --no-pager 'pkgctl-*.service' 2>/dev/null && echo ':ok' || echo ':failed'; } |
    awk '$0==":ok" || $0==":failed" {print "probe\tunits\t" substr($0,2); next}
      length($0)<2048 {
        i=($1=="*" || $1=="●") ? 2 : 1; name=$i;
        if (name ~ /^pkgctl-[A-Za-z0-9_.-]+\.service$/ && $(i+1)=="loaded" && ++n<=257) {
          sub(/^pkgctl-/,"",name); sub(/\.service$/,"",name); print "pkg\t" name "\t" $(i+2)
        }
      }'
fi
exit 0
"#;

pub async fn read(
    connection: &Connection,
    sudo: &super::Sudo,
    target: &str,
    elevated: bool,
) -> Result<Inventory> {
    let output = tokio::time::timeout(Duration::from_secs(20), async {
        if elevated {
            sudo.run(connection, target, SCRIPT, b"").await
        } else {
            connection.exec(SCRIPT).await
        }
    })
    .await
    .map_err(|_| Error::Timeout)??;
    Ok(parse(&super::checked(output)?))
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-+".contains(&b))
}
// Some LVM builds print byte counts with a zero fractional part. Never
// round non-integral values or accept the "<" prefix for estimated sizes.
fn byte_count(text: &str) -> Option<u64> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b == b'0')
        || text.ends_with('.')
    {
        return None;
    }
    whole.parse().ok()
}
fn parse(text: &str) -> Inventory {
    let mut out = Inventory::default();
    for line in text.lines().take(1100) {
        if line.len() > 1300 {
            continue;
        }
        let parts = line.split('\t').collect::<Vec<_>>();
        match parts.as_slice() {
            ["probe", key @ ("lvm" | "pvs" | "smb" | "packages" | "units"), status @ ("ok" | "failed" | "missing" | "unreadable" | "partial")] =>
            {
                out.sources.insert(key.to_string(), status.to_string());
            }
            ["vg", name, total, free] if identifier(name) => {
                let (Some(total), Some(free)) = (byte_count(total), byte_count(free)) else {
                    continue;
                };
                if total == 0
                    || free > total
                    || total > 9_007_199_254_740_991
                    || out.groups.iter().any(|g| g.name == *name)
                {
                    continue;
                }
                if out.groups.len() == 64 {
                    out.truncated = true;
                    continue;
                }
                out.groups.push(Group {
                    name: name.to_string(),
                    total,
                    free,
                    arrays: vec![],
                });
            }
            ["pv", group, name]
                if name.strip_prefix("md").is_some_and(|n| {
                    !n.is_empty() && n.len() <= 8 && n.bytes().all(|b| b.is_ascii_digit())
                }) =>
            {
                if let Some(g) = out.groups.iter_mut().find(|g| g.name == *group) {
                    if g.arrays.len() >= 64 {
                        out.truncated = true;
                    } else if !g.arrays.iter().any(|s| s == name) {
                        g.arrays.push(name.to_string());
                    }
                }
            }
            ["share", name, path]
                if !name.is_empty() && name.len() <= 256 && path.len() <= 1024 =>
            {
                let Some((volume, rest)) =
                    path.strip_prefix("/volume").and_then(|s| s.split_once('/'))
                else {
                    continue;
                };
                let volume = volume
                    .strip_prefix("USB")
                    .or_else(|| volume.strip_prefix("SATA"))
                    .unwrap_or(volume);
                if volume.is_empty()
                    || !volume.bytes().all(|b| b.is_ascii_digit())
                    || rest.is_empty()
                    || rest.contains('%')
                    || rest.split('/').any(|s| s == "..")
                    || name.chars().chain(path.chars()).any(char::is_control)
                    || out.shares.iter().any(|s| s.name.eq_ignore_ascii_case(name))
                {
                    continue;
                }
                if out.shares.len() == 256 {
                    out.truncated = true;
                    continue;
                }
                out.shares.push(Share {
                    name: name.to_string(),
                    path: path.to_string(),
                });
            }
            ["pkg", name, state] if identifier(name) => {
                if out.packages.len() == 256 && !out.packages.contains_key(*name) {
                    out.truncated = true;
                    continue;
                }
                let state = match *state {
                    "active" | "inactive" | "failed" | "activating" | "deactivating" => *state,
                    _ => "unknown",
                };
                out.packages.insert(name.to_string(), state.into());
            }
            _ => {}
        }
    }
    if !matches!(out.sources.get("pvs").map(String::as_str), Some("ok"))
        || !matches!(out.sources.get("lvm").map(String::as_str), Some("ok"))
    {
        for group in &mut out.groups {
            group.arrays.clear();
        }
    }
    out
}
#[cfg(test)]
fn fixture() -> String {
    // No reads of the real system configuration or package directory.
    SCRIPT.replace("[ -d /usr/syno ] && [ -r /etc.defaults/VERSION ] || exit 0",r#"
vgs() { echo '  vg1:512.00:123'; }
pvs() { echo '  vg1:/dev/md2'; echo ' vg1:/dev/md2'; echo ' vg2:/dev/md3'; echo ' vg1:/dev/mapper/hidden'; }
systemctl() { echo 'pkgctl-Photos.service loaded active running Photos'; echo 'pkgctl-Missing.service not-found inactive dead'; echo '* pkgctl-Drive.service loaded failed failed Drive'; }
"#)
        .replace("/etc/samba/smb.share.conf /etc/samba/smb.conf", "/dev/null")
        .replace("[ -f \"$f\" ] || continue", ":")
        .replace(r#"' "$f" 2>/dev/null"#, r#"' <<'EOF'
[global]
secret=hidden
path = /volume1/global
[My docs]
 path = "/volume2/My docs"
valid users = hidden
[USB drive]
 PATH = /volumeUSB1/usbshare
EOF"#)
        .replace("/var/packages", "/__qshell_test_missing__")
}
#[cfg(test)]
fn verify_fixture(inv: &Inventory) {
    assert_eq!(inv.shares.len(), 2);
    assert_eq!(inv.shares[1].path, "/volumeUSB1/usbshare");
    assert_eq!(inv.packages.len(), 2);
    assert_eq!(inv.packages["Photos"], "active");
    assert_eq!(inv.packages["Drive"], "failed");
    assert_eq!(inv.sources["lvm"], "ok");
    assert_eq!(inv.sources["pvs"], "ok");
    assert_eq!(inv.groups[0].arrays, ["md2"]);
    assert_eq!(inv.sources["smb"], "ok");
    assert_eq!(inv.sources["units"], "ok");
    assert_eq!(inv.sources["packages"], "missing");
}
#[cfg(test)]
pub(crate) async fn test_script(connection: &Connection) {
    let raw = super::checked(connection.exec(&fixture()).await.unwrap()).unwrap();
    assert!(!raw.contains("hidden"));
    verify_fixture(&parse(&raw));
    let failed = fixture().replace("echo '  vg1:512.00:123'", "return 1");
    let inv = parse(&super::checked(connection.exec(&failed).await.unwrap()).unwrap());
    assert_eq!(inv.sources["lvm"], "failed");
    assert!(inv.groups.is_empty());
    assert_eq!(inv.shares.len(), 2);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ignores_invalid_numbers_unrelated_sections_and_unrecognized_states() {
        let inv=parse("vg\tvg1\t1000\t300\nvg\tvg2\t100\t101\nvg\tvg3\t<7\t2\nshare\t照片 库\t/volume1/photos\nshare\tbad\t/etc\nshare\tbad\t/volume1/../x\npkg\tFileStation\tunknown\npkg\tFileStation\tactive\npkg\tDrive\tunexpected");
        assert_eq!(inv.groups.len(), 1);
        assert_eq!(inv.shares.len(), 1);
        assert_eq!(inv.packages["FileStation"], "active");
        assert_eq!(inv.packages["Drive"], "unknown");
        let inv = parse(
            &(0..300)
                .map(|i| format!("pkg\tapp{i}\tactive\n"))
                .collect::<String>(),
        );
        assert!(inv.truncated);
        assert_eq!(inv.packages.len(), 256);
    }
    #[test]
    fn only_direct_md_links_from_successful_sources_are_used() {
        let body = "probe\tlvm\tok\nvg\tvg1\t1000\t200\npv\tvg1\tmd2\npv\tvg1\tmd3\npv\tvg1\tmd2p1\npv\tvg1\tmd-1\n";
        assert!(parse(body).groups[0].arrays.is_empty());
        assert!(parse(&format!("{body}probe\tpvs\tfailed")).groups[0]
            .arrays
            .is_empty());
        assert_eq!(
            parse(&format!("{body}probe\tpvs\tok")).groups[0].arrays,
            ["md2", "md3"]
        );
    }
    #[test]
    fn parses_source_status_and_strict_byte_counts() {
        let inv=parse("probe\tlvm\tfailed\nprobe\tinvalid\tok\nprobe\tsmb\toops\nvg\tvg1\t400.0\t120.00\nvg\tvg2\t123.01\t1\nshare\tDisk\t/volumeSATA1/ext\nshare\tdisk\t/volume1/folder");
        assert_eq!(inv.groups.len(), 1);
        assert_eq!(inv.groups[0].free, 120);
        assert_eq!(inv.shares.len(), 1);
        assert_eq!(inv.sources.len(), 1);
        assert_eq!(inv.sources["lvm"], "failed");
    }
    #[test]
    #[cfg_attr(windows, ignore = "needs Git sh and awk on PATH")]
    fn shell_only_extracts_explicit_share_paths_and_loaded_services() {
        let script = fixture();
        let output = std::process::Command::new("sh")
            .args(["-c", &script])
            .output()
            .unwrap();
        let raw = String::from_utf8(output.stdout).unwrap();
        assert!(output.status.success() && !raw.contains("hidden"));
        let inv = parse(&raw);
        assert_eq!(inv.groups[0].free, 123);
        assert_eq!(inv.shares[0].path, "/volume2/My docs");
        verify_fixture(&inv);
    }
}
