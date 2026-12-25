//! One-shot, opt-in DSM disk snapshot. No self-tests, SMART enablement or
//! device names from the webview. This is separate from automatic diagnostics.
use super::{checked, Sudo};
use crate::{
    error::{Error, Result},
    ssh::client::Connection,
};
use serde::Serialize;
use std::time::Duration;

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    available: bool,
    truncated: bool,
    drives: Vec<Drive>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Drive {
    name: String,
    model: String,
    bytes: Option<u64>,
    health: Health,
    temperature: Option<i16>,
    hours: Option<u64>,
    reallocated: Option<u64>,
    pending: Option<u64>,
    uncorrectable: Option<u64>,
    media_errors: Option<u64>,
    warning: Option<u64>,
    #[serde(skip)]
    passed: bool,
}

#[derive(Default, Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Health {
    #[default]
    Unknown,
    Passed,
    Failed,
    Warning,
    Denied,
    Standby,
    Timeout,
}

// DSM ships several smartctl versions, including ones without JSON support.
// Frame only the health/attribute output, never request serials or error logs.
// Use fixed system paths even for the optional administrator invocation.
const SCRIPT: &str = r#"
PATH=/usr/syno/bin:/usr/syno/sbin:/usr/sbin:/usr/bin:/sbin:/bin
export PATH LC_ALL=C
[ -d /usr/syno ] && [ -r /etc.defaults/VERSION ] || exit 0
smart=$(command -v smartctl 2>/dev/null) || smart=
[ -z "$smart" ] || echo tool
count=0
for sys in /sys/block/sata* /sys/block/sd* /sys/block/sas* /sys/block/nvme*n*; do
  name=${sys##*/}
  case "$name" in *[!a-z0-9]*) continue;; esac
  device=/dev/$name
  [ -b "$device" ] && [ ! -f "$sys/partition" ] || continue
  count=$((count+1))
  if [ "$count" -gt 64 ]; then echo truncated; break; fi
  printf 'disk:%s\n' "$name"
  if [ -r "$sys/device/model" ]; then head -n 1 "$sys/device/model" | sed 's/^/model:/'; fi
  if [ -r "$sys/size" ]; then head -n 1 "$sys/size" | sed 's/^/size:/'; fi
  [ -n "$smart" ] || continue
  case "$name" in nvme*) set -- -H -A;; *) set -- -n standby -H -A;; esac
  if command -v timeout >/dev/null 2>&1; then
    result=$(timeout 5 "$smart" "$@" "$device" 2>&1); status=$?
  else
    result=$("$smart" "$@" "$device" 2>&1); status=$?
  fi
  printf '%s\n' "$result" | head -n 128 | sed 's/^/data:/'
  printf 'exit:%s\n' "$status"
done
exit 0
"#;

pub async fn read(
    connection: &Connection,
    sudo: &Sudo,
    target: &str,
    elevated: bool,
) -> Result<Snapshot> {
    let query = async {
        if elevated {
            sudo.run(connection, target, SCRIPT, b"").await
        } else {
            connection.exec(SCRIPT).await
        }
    };
    let output = tokio::time::timeout(Duration::from_secs(45), query)
        .await
        .map_err(|_| Error::Timeout)??;
    Ok(parse(&checked(output)?))
}

fn parse(raw: &str) -> Snapshot {
    let mut snapshot = Snapshot::default();
    for line in raw.lines().take(9000) {
        if line == "tool" {
            snapshot.available = true;
            continue;
        }
        if line == "truncated" {
            snapshot.truncated = true;
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key == "disk" {
            if snapshot.drives.len() >= 64 {
                snapshot.truncated = true;
                break;
            }
            snapshot.drives.push(Drive {
                name: value.chars().take(32).collect(),
                ..Drive::default()
            });
            continue;
        }
        let Some(disk) = snapshot.drives.last_mut() else {
            continue;
        };
        let value = value.trim();
        match key {
            "model" => disk.model = value.chars().take(96).collect(),
            "size" => disk.bytes = value.parse::<u64>().ok().and_then(|v| v.checked_mul(512)),
            "data" => disk.attribute(value),
            "exit" => disk.finish(value.parse().ok()),
            _ => (),
        }
    }
    snapshot
}

fn number(raw: &str) -> Option<u64> {
    let n = raw.split_whitespace().next()?.replace(',', "");
    if let Some(hex) = n.strip_prefix("0x") {
        u64::from_str_radix(hex, 16).ok()
    } else {
        n.parse().ok()
    }
}
fn temperature(raw: &str) -> Option<i16> {
    raw.split_whitespace()
        .next()?
        .parse::<i16>()
        .ok()
        .filter(|t| (-40..=125).contains(t))
}

impl Drive {
    fn attribute(&mut self, line: &str) {
        if line.contains("Permission denied") || line.contains("Operation not permitted") {
            self.health = Health::Denied;
        } else if line.contains("STANDBY mode") || line.contains("SLEEP mode") {
            self.health = Health::Standby;
        }
        if let Some((key, value)) = line.split_once(':') {
            let raw = value.trim();
            match key.trim() {
                "SMART overall-health self-assessment test result" | "SMART Health Status" => {
                    match raw {
                        "PASSED" | "OK" => self.passed = true,
                        _ if raw.starts_with("FAIL") || raw.starts_with("BAD") => {
                            self.health = Health::Failed
                        }
                        _ => (),
                    }
                }
                "Temperature" | "Current Drive Temperature" => self.temperature = temperature(raw),
                "Power On Hours" => self.hours = number(raw),
                "Media and Data Integrity Errors" => self.media_errors = number(raw),
                "Critical Warning" => self.warning = number(raw),
                _ => (),
            }
        }
        // ATA attributes: RAW_VALUE starts in column ten. Check the name too:
        // several vendors reuse attribute IDs for different SSD counters.
        let mut columns = line.split_whitespace();
        let (Some(id), Some(name), Some(raw)) = (columns.next(), columns.next(), columns.nth(7))
        else {
            return;
        };
        match (id, name) {
            ("5", "Reallocated_Sector_Ct" | "Reallocated_Sector_Count") => {
                self.reallocated = number(raw)
            }
            ("9", "Power_On_Hours" | "Power_On_Hours_and_Msec") => {
                self.hours = number(raw.split('+').next().unwrap_or_default())
            }
            ("190", "Airflow_Temperature_Cel") if self.temperature.is_none() => {
                self.temperature = temperature(raw)
            }
            ("194", "Temperature_Celsius" | "Temperature_Internal") => {
                self.temperature = temperature(raw)
            }
            ("197", "Current_Pending_Sector" | "Current_Pending_Sector_Count") => {
                self.pending = number(raw)
            }
            ("198", "Offline_Uncorrectable") => self.uncorrectable = number(raw),
            _ => (),
        }
    }

    fn finish(&mut self, exit: Option<u8>) {
        // Never infer success from exit status alone. In particular, timeout
        // can return 124, which overlaps smartctl's bitmask of error flags.
        if self.health != Health::Unknown {
            return;
        }
        let counters = [
            self.reallocated,
            self.pending,
            self.uncorrectable,
            self.media_errors,
            self.warning,
        ];
        self.health = match exit {
            Some(124 | 137 | 143) => Health::Timeout,
            Some(code) if code & 7 == 0 && code & 8 != 0 => Health::Failed,
            _ if counters.iter().flatten().any(|&v| v > 0) => Health::Warning,
            Some(code) if code & 7 == 0 && code & 0xf0 != 0 => Health::Warning,
            Some(0) if self.passed => Health::Passed,
            _ => Health::Unknown,
        };
    }
}

/// Exercise the actual shell loop over SSH with disposable fixtures only.
#[cfg(test)]
pub(crate) async fn test_script(connection: &Connection) {
    let script = SCRIPT
        .replace("[ -d /usr/syno ] && [ -r /etc.defaults/VERSION ] || exit 0", r#"
        base=$(mktemp -d) || exit 1
        trap 'rm -f "$base/smartctl"; rmdir "$base"' EXIT
        PATH="$base:$PATH"
        cat > "$base/smartctl" <<'TOOL'
#!/bin/sh
case "$*" in
  '-n standby -H -A /fixture/sata1') echo 'Device is in STANDBY mode, exit(2)'; exit 2;;
  '-H -A /fixture/nvme0n1') echo 'SMART overall-health self-assessment test result: PASSED'; echo 'Temperature: 41 Celsius';;
  *) exit 1;;
esac
TOOL
        chmod 700 "$base/smartctl"
        "#)
        .replace("/sys/block/sata* /sys/block/sd* /sys/block/sas* /sys/block/nvme*n*", "/fixture/sata1 /fixture/nvme0n1")
        .replace("device=/dev/$name", "device=/fixture/$name")
        .replace("[ -b \"$device\" ]", "true");
    assert!(!script.contains("/dev/$name"));
    let raw = checked(connection.exec(&script).await.unwrap()).unwrap();
    let snapshot = parse(&raw);
    assert_eq!(snapshot.drives.len(), 2);
    assert_eq!(snapshot.drives[0].health, Health::Standby);
    assert_eq!(snapshot.drives[1].health, Health::Passed);
    assert_eq!(snapshot.drives[1].temperature, Some(41));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_ata_raw_counters_without_mistaking_normalized_values_for_temperature() {
        let snapshot = parse(
            "tool\ndisk:sata1\nmodel:Example HDD  \nsize:4096\n\
            data:SMART overall-health self-assessment test result: PASSED\n\
            data:  5 Reallocated_Sector_Ct 0x0033 100 100 010 Pre-fail Always - 0\n\
            data:  9 Power_On_Hours 0x0032 092 092 000 Old_age Always - 9371\n\
            data:194 Temperature_Celsius 0x0022 093 086 000 Old_age Always - 39 (Min/Max 20/47)\n\
            data:197 Current_Pending_Sector 0x0012 100 100 000 Old_age Always - 2\nexit:0",
        );
        let d = &snapshot.drives[0];
        assert_eq!(d.bytes, Some(2097152));
        assert_eq!(d.temperature, Some(39));
        assert_eq!(d.hours, Some(9371));
        assert_eq!(d.reallocated, Some(0));
        assert_eq!(d.pending, Some(2));
        assert_eq!(d.health, Health::Warning);
    }
    #[test]
    fn nvme_critical_warnings_and_scsi_health() {
        let snapshot = parse(
            "tool\ndisk:nvme0n1\ndata:Temperature: 46 Celsius\ndata:Power On Hours: 14,007\n\
            data:Critical Warning: 0x02\ndata:Media and Data Integrity Errors: 0\nexit:0\n\
            disk:sda\ndata:SMART Health Status: OK\ndata:Current Drive Temperature: 37 C\nexit:0",
        );
        let d = &snapshot.drives[0];
        assert_eq!(d.hours, Some(14007));
        assert_eq!(d.warning, Some(2));
        assert_eq!(d.health, Health::Warning);
        assert_eq!(snapshot.drives[1].temperature, Some(37));
        assert_eq!(snapshot.drives[1].health, Health::Passed);
    }
    #[test]
    fn unavailable_data_is_never_a_pass() {
        for (data, status, expected) in [
            ("", 0, Health::Unknown),
            ("Permission denied", 2, Health::Denied),
            ("Device is in STANDBY mode, exit(2)", 2, Health::Standby),
            ("SMART Health Status: OK", 4, Health::Unknown),
            ("", 124, Health::Timeout),
            (
                "SMART overall-health self-assessment test result: FAILED!",
                8,
                Health::Failed,
            ),
            ("Temperature: 255 Celsius", 0, Health::Unknown),
        ] {
            let result = parse(&format!("tool\ndisk:sdb\ndata:{data}\nexit:{status}"));
            assert_eq!(result.drives[0].health, expected);
            assert_eq!(result.drives[0].temperature, None);
        }
    }
}
