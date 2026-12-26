//! Agentless administration: metrics, processes, services and scheduled jobs.

pub mod monitor;
pub mod history;
pub mod diagnostics;
pub mod smart;
pub mod batch;
pub mod nas;

use std::{collections::HashMap, sync::Mutex};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    error::{Error, Result},
    sftp::transfer::quote,
    ssh::client::{Connection, ExecOutput, Peer},
};

/// How this login can become root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Root {
    Already,
    /// sudo asks for nothing.
    Free,
    Password,
    /// There is no sudo.
    Never,
}

/// Answers all three questions in one round trip.
pub(crate) async fn root(connection: &Connection) -> Result<Root> {
    let mut known = connection.checks.root.lock().await;
    if let Some(root) = known.get() {
        return Ok(root);
    }
    let script = "if [ \"$(id -u)\" = 0 ]; then echo already; \
                  elif ! command -v sudo >/dev/null 2>&1; then echo never; \
                  elif sudo -n true >/dev/null 2>&1; then echo free; else echo password; fi";
    let output = connection.exec(&format!("sh -c {}", quote(script))).await?;
    Ok(known.set(match output.stdout.trim_ascii() {
        b"already" => Root::Already,
        b"free" => Root::Free,
        b"password" => Root::Password,
        _ => Root::Never,
    }))
}

/// Manually entered sudo passwords. SSH passwords stay on their own connection.
/// Each is kept with the server that accepted it, since a host entry can be
/// changed to point to a different machine.
#[derive(Default)]
pub struct Sudo(Mutex<HashMap<String, (Peer, Zeroizing<String>)>>);

impl Sudo {
    fn get(&self, target: &str, peer: &Peer) -> Option<Zeroizing<String>> {
        let map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.get(target).filter(|(known, _)| known == peer).map(|(_, password)| password.clone())
    }

    fn put(&self, target: &str, password: Option<(Peer, Zeroizing<String>)>) {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match password {
            Some(password) => map.insert(target.into(), password),
            None => map.remove(target),
        };
    }

    pub fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    async fn accepts(connection: &Connection, password: &str) -> Result<bool> {
        let input = Zeroizing::new(format!("{password}\n"));
        // -k makes sudo check the password even if a ticket is still valid.
        let output = connection.exec_with("sudo -k -S -p '' true", input.as_bytes()).await?;
        Ok(output.code == Some(0))
    }

    /// Checks a password with sudo and remembers it if it is right.
    pub async fn unlock(&self, connection: &Connection, target: &str, password: String) -> Result<()> {
        let password = Zeroizing::new(password);
        if !Self::accepts(connection, &password).await? {
            self.put(target, None);
            return Err(Error::WrongPassword);
        }
        self.put(target, Some((connection.peer.clone(), password)));
        Ok(())
    }

    /// Prefer an explicitly unlocked sudo credential. Never copy a login password
    /// into the target-wide cache: reconnecting must start with a fresh candidate.
    pub async fn password(&self, connection: &Connection, target: &str) -> Result<Zeroizing<String>> {
        if let Some(password) = self.get(target, &connection.peer) {
            return Ok(password);
        }
        // Docker starts several requests together. Share one check per SSH
        // connection, including a rejection, without blocking other hosts.
        let mut login = connection.login_password.lock().await;
        let password = login.as_mut().ok_or(Error::NeedsSudo)?;
        if !password.sudo_verified {
            if !Self::accepts(connection, &password.value).await? {
                *login = None;
                return Err(Error::NeedsSudo);
            }
            password.sudo_verified = true;
        }
        Ok(password.value.clone())
    }

    /// Runs a script as root: directly when already root, otherwise via sudo.
    /// `input` reaches the script on stdin, after the password line sudo eats.
    pub async fn run(
        &self,
        connection: &Connection,
        target: &str,
        script: &str,
        input: &[u8],
    ) -> Result<ExecOutput> {
        let command = format!("sh -c {}", quote(script));
        match root(connection).await? {
            Root::Already => return connection.exec_with(&command, input).await,
            Root::Never => return Err(Error::Denied),
            Root::Free => {
                let output = connection
                    .exec_with(&format!("LC_ALL=C sudo -n {command}"), input)
                    .await?;
                if !refused(&output) {
                    return Ok(output);
                }
                // The rules changed. sudo ran nothing, so trying again is safe.
                connection.checks.root.lock().await.clear();
            }
            Root::Password => {}
        }
        let password = self.password(connection, target).await?;
        // Without -k sudo may skip reading the password and leave it in stdin,
        // where it would end up as data for the script.
        let mut full = Zeroizing::new(format!("{}\n", password.as_str()).into_bytes());
        full.extend_from_slice(input);
        connection.exec_with(&format!("sudo -k -S -p '' {command}"), &full).await
    }
}

/// Whether `sudo -n` gave up because it needs a password.
fn refused(output: &ExecOutput) -> bool {
    output.code == Some(1)
        && output.stdout.is_empty()
        && output.stderr.starts_with(b"sudo: ")
        && text(&output.stderr).contains("password is required")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim_end().to_owned()
}

/// Turns a failed command into an error that carries its message.
pub fn checked(output: ExecOutput) -> Result<String> {
    if output.code == Some(0) {
        return Ok(text(&output.stdout));
    }
    let message = text(&output.stderr);
    Err(Error::Command(if message.is_empty() { text(&output.stdout) } else { message }))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Process {
    pub pid: u32,
    pub ppid: u32,
    pub user: String,
    pub cpu: f64,
    pub mem: f64,
    pub rss: u64,
    pub state: String,
    pub elapsed: String,
    pub command: String,
}

fn parse_processes(output: &str) -> Vec<Process> {
    output
        .lines()
        .filter_map(|line| {
            let mut rest = line.trim_start();
            let mut next = || {
                let (field, tail) = rest.split_once(char::is_whitespace)?;
                rest = tail.trim_start();
                Some(field)
            };
            Some(Process {
                pid: next()?.parse().ok()?,
                ppid: next()?.parse().ok()?,
                user: next()?.into(),
                cpu: next()?.parse().unwrap_or(0.0),
                mem: next()?.parse().unwrap_or(0.0),
                rss: next()?.parse::<u64>().unwrap_or(0) * 1024,
                state: next()?.into(),
                elapsed: next()?.into(),
                command: rest.trim_end().into(),
            })
        })
        .collect()
}

pub async fn processes(connection: &Connection) -> Result<Vec<Process>> {
    let output = connection
        .exec("LC_ALL=C ps -eo pid=,ppid=,user:32=,pcpu=,pmem=,rss=,stat=,etime=,args=")
        .await?;
    if output.code != Some(0) {
        return Err(Error::Unsupported("ps"));
    }
    Ok(parse_processes(&text(&output.stdout)))
}

pub async fn kill(
    connection: &Connection,
    sudo: &Sudo,
    target: &str,
    pid: u32,
    force: bool,
) -> Result<()> {
    if pid <= 1 {
        return Err(Error::Invalid("this process cannot be ended".into()));
    }
    let command = format!("kill -{} {pid}", if force { "KILL" } else { "TERM" });
    if connection.exec(&command).await?.code == Some(0) {
        return Ok(());
    }
    // Not ours, or already gone. In the second case root fails as well.
    checked(sudo.run(connection, target, &command, b"").await?).map(drop)
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    pub name: String,
    pub description: String,
    /// `active`, `inactive`, `failed`, ...
    pub active: String,
    pub sub: String,
    /// `enabled`, `disabled`, `static`, ...
    pub startup: String,
}

fn parse_services(units: &str, files: &str) -> Vec<Service> {
    let startup: HashMap<&str, &str> = files
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            Some((fields.next()?, fields.next()?))
        })
        .collect();
    let mut services: Vec<Service> = units
        .lines()
        .filter_map(|line| {
            // Older systemd marks failed units with a leading dot.
            let line = line.trim_start_matches(|c: char| c.is_whitespace() || "●*○×↻".contains(c));
            let mut fields = line.split_whitespace();
            let (unit, load) = (fields.next()?, fields.next()?);
            let (active, sub) = (fields.next()?, fields.next()?);
            (load != "not-found").then(|| Service {
                name: unit.into(),
                active: active.into(),
                sub: sub.into(),
                startup: startup.get(unit).copied().unwrap_or("").into(),
                description: fields.collect::<Vec<_>>().join(" "),
            })
        })
        .collect();
    for (unit, state) in startup {
        if !unit.contains("@.") && !services.iter().any(|s| s.name == unit) {
            services.push(Service {
                name: unit.into(),
                description: String::new(),
                active: "inactive".into(),
                sub: "dead".into(),
                startup: state.into(),
            });
        }
    }
    services.sort_by(|a, b| a.name.cmp(&b.name));
    services
}

pub async fn services(connection: &Connection) -> Result<Vec<Service>> {
    if connection.exec("test -d /run/systemd/system").await?.code != Some(0) {
        return Err(Error::Unsupported("systemd"));
    }
    let options = "--type=service --all --no-pager --no-legend --plain";
    let units = connection.exec(&format!("LC_ALL=C systemctl list-units {options}")).await?;
    let files = connection
        .exec("LC_ALL=C systemctl list-unit-files --type=service --no-pager --no-legend")
        .await?;
    Ok(parse_services(&checked(units)?, &checked(files)?))
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
    Reload,
    Enable,
    Disable,
}

fn check_unit(name: &str) -> Result<()> {
    let valid = name.ends_with(".service")
        && !name.starts_with('-')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "@:._-\\".contains(c));
    if valid { Ok(()) } else { Err(Error::Invalid("invalid service name".into())) }
}

pub async fn service_action(
    connection: &Connection,
    sudo: &Sudo,
    target: &str,
    name: &str,
    action: ServiceAction,
) -> Result<()> {
    check_unit(name)?;
    let verb = match action {
        ServiceAction::Start => "start",
        ServiceAction::Stop => "stop",
        ServiceAction::Restart => "restart",
        ServiceAction::Reload => "reload",
        ServiceAction::Enable => "enable",
        ServiceAction::Disable => "disable",
    };
    let script = format!("systemctl {verb} {}", quote(name));
    checked(sudo.run(connection, target, &script, b"").await?).map(drop)
}

pub async fn service_logs(
    connection: &Connection,
    sudo: &Sudo,
    target: &str,
    name: &str,
) -> Result<String> {
    check_unit(name)?;
    let script = format!("journalctl -u {} -n 300 --no-pager -o short-iso", quote(name));
    match sudo.run(connection, target, &script, b"").await {
        // Members of `adm` or `systemd-journal` can read logs without sudo.
        Err(Error::NeedsSudo | Error::Denied) => checked(connection.exec(&script).await?),
        output => checked(output?),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Schedules {
    pub crontab: String,
    pub editable: bool,
    /// None means no DSM scheduler was detected. An empty string means the tool
    /// exists but returned no visible tasks or could not be queried.
    pub dsm: Option<String>,
    /// Files under /etc, shown for reference.
    pub system: Vec<(String, String)>,
    pub timers: String,
}

/// Collect independent sources. Only a successfully read user crontab is
/// eligible for editing; system files, DSM tasks and timers are informational.
pub async fn schedules(connection: &Connection, sudo: &Sudo, target: &str) -> Result<Schedules> {
    // DSM's scheduler is separate from the current user's crontab. Only run
    // the read-only query at its system path, never a program from user PATH.
    let probe = "test -f /usr/syno/bin/synoschedtask || test -f /usr/syno/sbin/synoschedtask";
    let dsm = if connection.exec(probe).await?.code == Some(0) {
        let query = "if test -x /usr/syno/bin/synoschedtask; then /usr/syno/bin/synoschedtask --get; \
                     else /usr/syno/sbin/synoschedtask --get; fi";
        let output = match sudo.run(connection, target, query, b"").await {
            Ok(output) if output.code == Some(0) => output,
            _ => connection.exec(query).await?,
        };
        Some(if output.code == Some(0) { text(&output.stdout) } else { String::new() })
    } else {
        None
    };
    let list = r#"for f in /etc/crontab /etc/cron.d/*; do
        [ -r "$f" ] && [ -f "$f" ] && echo "@@$f" && grep -vE '^[[:space:]]*(#|$)' "$f"
    done"#;
    let mut system = connection.exec(list).await?;
    if dsm.is_some() && connection.exec("test -f /etc/crontab && ! test -r /etc/crontab").await?.code == Some(0) {
        if let Ok(output) = sudo.run(connection, target, "cat /etc/crontab", b"").await {
            if output.code == Some(0) {
                system.stdout.extend_from_slice(b"\n@@/etc/crontab\n");
                system.stdout.extend_from_slice(&output.stdout);
            }
        }
    }
    let mut files: Vec<(String, String)> = vec![];
    for line in text(&system.stdout).lines() {
        if let Some(name) = line.strip_prefix("@@") {
            files.push((name.into(), String::new()));
        } else if let Some((_, body)) = files.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    files.retain(|(_, body)| !body.is_empty());
    let timers = connection
        .exec("test -d /run/systemd/system && LC_ALL=C systemctl list-timers --all --no-pager")
        .await?;
    schedule_view(read_crontab(connection).await, files, text(&timers.stdout), dsm)
}

fn schedule_view(
    user: Result<String>,
    system: Vec<(String, String)>,
    timers: String,
    dsm: Option<String>,
) -> Result<Schedules> {
    // Failure to read the user table must not hide other schedules or enable writes.
    let (crontab, editable) = match user {
        Ok(table) => (table, true),
        Err(Error::Unsupported("cron") | Error::Command(_)) => (String::new(), false),
        Err(error) => return Err(error),
    };
    Ok(Schedules {
        crontab,
        editable,
        dsm,
        system,
        timers,
    })
}

async fn read_crontab(connection: &Connection) -> Result<String> {
    let output = connection.exec("PATH=$PATH:/usr/sbin:/sbin:/usr/local/bin LC_ALL=C crontab -l").await?;
    match output.code {
        Some(0) => Ok(String::from_utf8_lossy(&output.stdout).into_owned()),
        Some(127) => Err(Error::Unsupported("cron")),
        // A user without a crontab is normal. Anything else must be reported,
        // or saving would replace jobs we failed to read.
        _ if text(&output.stderr).contains("no crontab for") => Ok(String::new()),
        _ => checked(output),
    }
}

/// Replaces the user's crontab. cron checks the syntax and keeps the old
/// table when it is wrong.
pub async fn save_crontab(connection: &Connection, expected: &str, new: &str) -> Result<()> {
    if read_crontab(connection).await? != expected {
        return Err(Error::Conflict);
    }
    let mut table = new.replace("\r\n", "\n");
    if !table.is_empty() && !table.ends_with('\n') {
        table.push('\n');
    }
    checked(connection.exec_with("PATH=$PATH:/usr/sbin:/sbin:/usr/local/bin crontab -", table.as_bytes()).await?).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_crontab_preserves_read_only_schedules() {
        let files = vec![("/etc/crontab".into(), "0 2 * * * root backup".into())];
        let view = schedule_view(Err(Error::Unsupported("cron")), files.clone(),
            "daily.timer".into(), Some("Backup".into())).unwrap();
        assert!(!view.editable);
        assert_eq!(view.system, files);
        assert_eq!(view.timers, "daily.timer");
        assert_eq!(view.dsm.as_deref(), Some("Backup"));
        assert!(schedule_view(Err(Error::Dropped), vec![], String::new(), None).is_err());
    }

    #[test]
    fn parses_processes_with_spaces_in_the_command() {
        let list = parse_processes(
            "    1     0 root      0.0  0.1  9000 Ss   01-02:03:04 /sbin/init splash\n\
              4242     1 www-data 12.5  3.0 20480 Sl         05:00 nginx: worker  process\n bad line\n",
        );
        assert_eq!(list.len(), 2);
        assert_eq!((list[1].pid, list[1].cpu, list[1].rss), (4242, 12.5, 20480 * 1024));
        assert_eq!(list[1].command, "nginx: worker  process");
    }

    #[test]
    fn merges_units_with_unit_files() {
        let list = parse_services(
            "● bad.service loaded failed failed Broken thing\nssh.service loaded active running OpenBSD Secure Shell\n\
             gone.service not-found inactive dead gone.service\n",
            "ssh.service enabled enabled\nidle.service disabled enabled\ngetty@.service enabled enabled\n",
        );
        let names: Vec<_> = list.iter().map(|s| (s.name.as_str(), s.active.as_str(), s.startup.as_str())).collect();
        assert_eq!(
            names,
            [("bad.service", "failed", ""), ("idle.service", "inactive", "disabled"), ("ssh.service", "active", "enabled")]
        );
        assert_eq!(list[2].description, "OpenBSD Secure Shell");
    }

    #[test]
    fn unit_names_are_validated() {
        assert!(check_unit("getty@tty1.service").is_ok());
        for bad in ["a b.service", "x;reboot.service", "-H.service", "ssh", "$(id).service"] {
            assert!(check_unit(bad).is_err(), "{bad}");
        }
    }
}
