//! One explicitly confirmed command per saved host. No PTY, password injection,
//! automatic retries or persistence of the command or its output.
use crate::{
    error::{Error, Result},
    ssh::prompt::Prompter,
    AppState,
};
use futures_util::{stream, StreamExt};
use russh::{client::Msg, Channel, ChannelMsg};
use serde::Serialize;
use std::{collections::HashSet, sync::Arc, time::Duration};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

const LIMIT: usize = 65536;
pub use crate::hosts::SavedTarget as Target;
fn validate(targets: &[Target], command: &str) -> Result<()> {
    let mut ids = HashSet::new();
    if !(1..=8).contains(&targets.len())
        || targets
            .iter()
            .any(|t| t.id.is_empty() || t.id.starts_with("quick:") || !ids.insert(&t.id))
        || command.trim().is_empty()
        || command.len() > 8192
        || command.contains('\0')
    {
        return Err(Error::Invalid("Invalid batch command or targets".into()));
    }
    Ok(())
}
#[derive(Debug, Serialize)]
pub struct Output {
    pub code: Option<u32>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}
#[derive(Serialize)]
pub struct Row {
    id: String,
    result: Result<Output>,
}
fn append(buf: &mut Vec<u8>, bytes: &[u8]) -> bool {
    let n = bytes.len().min(LIMIT - buf.len());
    buf.extend_from_slice(&bytes[..n]);
    n < bytes.len()
}
// Drain excess bytes without growing the buffers or blocking the remote writer.
pub async fn execute(
    mut channel: Channel<Msg>,
    command: &str,
    cancel: &CancellationToken,
    limit: Duration,
) -> Result<Output> {
    let result = tokio::select! {
        biased;
        () = cancel.cancelled() => Err(Error::Cancelled),
        result = timeout(limit, async {
            let (mut stdout,mut stderr,mut truncated,mut code)=(vec![],vec![],false,None);
            channel.exec(true,command).await?;
            channel.eof().await?;
            while let Some(msg)=channel.wait().await {
                match msg {
                    ChannelMsg::Data{data} => truncated |= append(&mut stdout,&data),
                    ChannelMsg::ExtendedData{data,..} => truncated |= append(&mut stderr,&data),
                    ChannelMsg::ExitStatus{exit_status} => code=Some(exit_status),
                    ChannelMsg::Failure => return Err(Error::Ssh("Command refused".into())),
                    _=>{}
                }
            }
            Ok(Output{code,stdout:String::from_utf8_lossy(&stdout).into_owned(),stderr:String::from_utf8_lossy(&stderr).into_owned(),truncated})
        }) => result.unwrap_or(Err(Error::CommandTimeout)),
    };
    if result.is_err() {
        let _ = timeout(Duration::from_millis(500), channel.close()).await;
    }
    result
}

async fn one(
    app: &AppState,
    prompt: Arc<dyn Prompter>,
    target: &Target,
    command: &str,
    cancel: &CancellationToken,
) -> Result<Output> {
    if !app.vault.is_unlocked() {
        return Err(Error::VaultLocked);
    }
    target.check(&app.db)?;
    let (connection, channel) = tokio::select! {
        biased;
        ()=cancel.cancelled()=>return Err(Error::Cancelled),
        opened=timeout(Duration::from_secs(60),app.sessions.open_session(&app.db,&app.vault,prompt,&target.id))=>opened.map_err(|_|Error::Timeout)??,
    };
    // A pooled login may predate an edit. Compare the actual peer against
    // the immutable confirmation, not just the latest database row.
    target.check(&app.db)?;
    let peer = &connection.peer;
    if peer.address != target.address
        || peer.username != target.username
        || peer.port != target.port
    {
        return Err(Error::MonitorChanged);
    }
    if !app.vault.is_unlocked() {
        return Err(Error::VaultLocked);
    }
    execute(channel, command, cancel, Duration::from_secs(30)).await
}

pub async fn run(
    app: &AppState,
    prompt: Arc<dyn Prompter>,
    targets: Vec<Target>,
    command: &str,
    cancel: &CancellationToken,
    events: tauri::ipc::Channel<serde_json::Value>,
) -> Result<Vec<Row>> {
    validate(&targets, command)?;
    for target in &targets {
        target.check(&app.db)?;
    }
    let jobs = stream::iter(targets).map(|target| {
        let prompt = prompt.clone();
        let events = &events;
        async move {
            let result = if cancel.is_cancelled()
                || events.send(serde_json::json!({"id":target.id})).is_err()
            {
                cancel.cancel();
                Err(Error::Cancelled)
            } else {
                one(app, prompt, &target, command, cancel).await
            };
            let row = Row {
                id: target.id,
                result,
            };
            // A fast host should not wait for another host's login prompt.
            // The final response also covers late channel delivery.
            if events.send(serde_json::json!(&row)).is_err() {
                cancel.cancel();
            }
            row
        }
    });
    Ok(jobs.buffer_unordered(3).collect().await)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::Db, hosts};
    #[test]
    fn confirmed_route_must_still_match_before_execution() {
        let db = Db::in_memory();
        db.conn().execute("INSERT INTO hosts(id,name,address,port,username,auth,created_at,updated_at) VALUES('id','NAS','nas',22,'me','ask',1,1)", []).unwrap();
        let target: Target =
            serde_json::from_value(serde_json::to_value(hosts::get(&db, "id").unwrap()).unwrap())
                .unwrap();
        target.check(&db).unwrap();
        db.conn().execute("UPDATE hosts SET port=2200", []).unwrap();
        assert_eq!(target.check(&db), Err(Error::MonitorChanged));
        let row = Row {
            id: target.id,
            result: Err(Error::MonitorChanged),
        };
        assert_eq!(
            serde_json::to_value(row).unwrap()["result"]["Err"]["code"],
            "monitor_changed"
        );
    }
    #[test]
    fn only_explicit_distinct_saved_targets_and_bounded_commands() {
        let host = |id: &str| Target {
            id: id.into(),
            name: "NAS".into(),
            address: "nas".into(),
            username: "u".into(),
            port: 22,
            proxy: "direct".into(),
            jump_host_id: None,
        };
        assert!(validate(&[host("a")], "date").is_ok());
        for group in [
            vec![],
            vec![host("quick:a")],
            vec![host("a"), host("a")],
            (0..9).map(|i| host(&i.to_string())).collect(),
        ] {
            assert!(validate(&group, "date").is_err());
        }
        for bad in ["\n ", "a\0b", &"x".repeat(8193)] {
            assert!(validate(&[host("a")], bad).is_err());
        }
    }
}
