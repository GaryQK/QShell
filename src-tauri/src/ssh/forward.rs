//! Port forwarding: local (-L), remote (-R) and dynamic SOCKS5 (-D).

use std::{
    collections::HashMap,
    net::{Ipv4Addr, Ipv6Addr},
    sync::{Arc, Mutex},
};

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{copy_bidirectional, AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinSet,
};
use tokio_util::sync::CancellationToken;

use super::client::Connection;
use crate::{
    db::Db,
    error::{Error, Result},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ForwardKind {
    Local,
    Remote,
    Dynamic,
}

/// Rules belong to this device, so they are not synced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Forward {
    #[serde(default)]
    pub id: String,
    pub host_id: String,
    pub kind: ForwardKind,
    pub bind_address: String,
    pub bind_port: u16,
    #[serde(default)]
    pub target_address: String,
    #[serde(default)]
    pub target_port: u16,
}

fn from_row(row: &Row) -> rusqlite::Result<Forward> {
    let kind: String = row.get(2)?;
    Ok(Forward {
        id: row.get(0)?,
        host_id: row.get(1)?,
        kind: match kind.as_str() {
            "remote" => ForwardKind::Remote,
            "dynamic" => ForwardKind::Dynamic,
            _ => ForwardKind::Local,
        },
        bind_address: row.get(3)?,
        bind_port: row.get(4)?,
        target_address: row.get(5)?,
        target_port: row.get(6)?,
    })
}

const COLUMNS: &str = "id, host_id, kind, bind_address, bind_port, target_address, target_port";

// The table name is always one of these constants, never supplied by the UI.
fn table(key: &str) -> &'static str {
    if key.starts_with("quick:") { "quick_forwards" } else { "forwards" }
}

pub fn list(db: &Db, host_id: &str) -> Result<Vec<Forward>> {
    let conn = db.conn();
    let mut stmt =
        conn.prepare(&format!("SELECT {COLUMNS} FROM {} WHERE host_id = ?1 ORDER BY bind_port", table(host_id)))?;
    let rows = stmt.query_map([host_id], from_row)?.collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

pub fn get(db: &Db, id: &str) -> Result<Forward> {
    db.conn()
        .query_row(&format!("SELECT {COLUMNS} FROM {} WHERE id = ?1", table(id)), [id], from_row)
        .optional()?
        .ok_or(Error::NotFound("forward"))
}

pub fn save(db: &Db, mut forward: Forward) -> Result<Forward> {
    let needs_target = forward.kind != ForwardKind::Dynamic;
    if forward.bind_port == 0
        || (needs_target && (forward.target_port == 0 || forward.target_address.trim().is_empty()))
    {
        return Err(Error::Invalid("enter an address and ports between 1 and 65535".into()));
    }
    if forward.bind_address.trim().is_empty() {
        forward.bind_address = "127.0.0.1".into();
    }
    // Later lookups may only have a rule ID. Mirror the host prefix so quick
    // rules stay in the temporary table even when edited or deleted by ID.
    if forward.id.is_empty() {
        let prefix = if forward.host_id.starts_with("quick:") { "quick:" } else { "" };
        forward.id = format!("{prefix}{}", uuid::Uuid::new_v4());
    } else if table(&forward.id) != table(&forward.host_id) {
        return Err(Error::Invalid("forward target changed".into()));
    }
    let kind = match forward.kind {
        ForwardKind::Local => "local",
        ForwardKind::Remote => "remote",
        ForwardKind::Dynamic => "dynamic",
    };
    db.conn().execute(
        &format!("INSERT OR REPLACE INTO {} (id, host_id, kind, bind_address, bind_port,
            target_address, target_port) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)", table(&forward.host_id)),
        params![
            forward.id, forward.host_id, kind, forward.bind_address.trim(), forward.bind_port,
            forward.target_address.trim(), forward.target_port
        ],
    )?;
    Ok(forward)
}

pub fn delete(db: &Db, id: &str) -> Result<()> {
    db.conn().execute(&format!("DELETE FROM {} WHERE id = ?1", table(id)), [id])?;
    Ok(())
}

/// Remote ports this client asked for, with the local address behind each.
/// Channels for any other port are refused: a hostile server could otherwise
/// reach into the user's network.
#[derive(Default)]
pub struct RemotePorts(Mutex<HashMap<u32, (String, u16)>>);

impl RemotePorts {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<u32, (String, u16)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn target(&self, port: u32) -> Option<(String, u16)> {
        self.lock().get(&port).cloned()
    }
}

/// Runs a rule until it is cancelled or the connection drops. `ready` is
/// called once the port is open.
pub async fn run(
    connection: Arc<Connection>,
    forward: Forward,
    cancel: CancellationToken,
    ready: impl FnOnce() + Send,
) -> Result<()> {
    if forward.kind == ForwardKind::Remote {
        return run_remote(connection, forward, cancel, ready).await;
    }
    let bind = forward.bind_address.trim_matches(['[', ']']);
    let listener = TcpListener::bind((bind, forward.bind_port)).await?;
    ready();
    // Dropping the set ends every open connection along with the rule.
    let mut open = JoinSet::new();
    let mut check = tokio::time::interval(std::time::Duration::from_secs(2));
    loop {
        tokio::select! {
            () = cancel.cancelled() => return Ok(()),
            _ = check.tick() => if connection.is_closed() {
                return Err(Error::Dropped);
            },
            Some(result) = open.join_next() => {
                // A fixed destination denied by server policy cannot work. A
                // SOCKS listener may still serve other permitted destinations.
                if forward.kind == ForwardKind::Local && matches!(result, Ok(Err(Error::ForwardDenied))) {
                    return Err(Error::ForwardDenied);
                }
            }
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                let (connection, forward) = (connection.clone(), forward.clone());
                open.spawn(async move {
                    match forward.kind {
                        ForwardKind::Dynamic => socks(connection, stream).await,
                        _ => {
                            relay(&connection, stream, &forward.target_address, forward.target_port).await
                        }
                    }
                });
            }
        }
    }
}

async fn relay(connection: &Connection, mut stream: TcpStream, host: &str, port: u16) -> Result<()> {
    stream.set_nodelay(true)?;
    let mut channel = connection.open_tcp(host, port).await?.into_stream();
    copy_bidirectional(&mut stream, &mut channel).await?;
    Ok(())
}

/// A minimal SOCKS5 server: CONNECT without authentication.
async fn socks(connection: Arc<Connection>, mut stream: TcpStream) -> Result<()> {
    stream.set_nodelay(true)?;
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).await?;
    if head[0] != 5 {
        return Ok(());
    }
    let mut methods = vec![0u8; head[1] as usize];
    stream.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        return Ok(stream.write_all(&[5, 0xff]).await?);
    }
    stream.write_all(&[5, 0]).await?;

    let mut request = [0u8; 4];
    stream.read_exact(&mut request).await?;
    let host = match request[3] {
        1 => {
            let mut ip = [0u8; 4];
            stream.read_exact(&mut ip).await?;
            Ipv4Addr::from(ip).to_string()
        }
        4 => {
            let mut ip = [0u8; 16];
            stream.read_exact(&mut ip).await?;
            Ipv6Addr::from(ip).to_string()
        }
        3 => {
            let mut name = vec![0u8; stream.read_u8().await? as usize];
            stream.read_exact(&mut name).await?;
            String::from_utf8(name).map_err(|_| Error::Invalid("invalid host name".into()))?
        }
        _ => return Ok(()),
    };
    let port = stream.read_u16().await?;
    let reply = |code: u8| [5, code, 0, 1, 0, 0, 0, 0, 0, 0];
    if request[1] != 1 {
        return Ok(stream.write_all(&reply(7)).await?);
    }
    match connection.open_tcp(&host, port).await {
        Ok(channel) => {
            stream.write_all(&reply(0)).await?;
            copy_bidirectional(&mut stream, &mut channel.into_stream()).await?;
        }
        Err(Error::ForwardDenied) => stream.write_all(&reply(2)).await?,
        Err(_) => stream.write_all(&reply(5)).await?,
    }
    Ok(())
}

async fn run_remote(
    connection: Arc<Connection>,
    forward: Forward,
    cancel: CancellationToken,
    ready: impl FnOnce() + Send,
) -> Result<()> {
    let port = u32::from(forward.bind_port);
    let target = (forward.target_address.clone(), forward.target_port);
    {
        let mut ports = connection.remote_ports.lock();
        if ports.contains_key(&port) {
            return Err(Error::Invalid("this port is already forwarded".into()));
        }
        ports.insert(port, target);
    }
    if connection.listen_remote(&forward.bind_address, port).await.is_err() {
        connection.remote_ports.lock().remove(&port);
        return Err(Error::ForwardDenied);
    }
    ready();
    let mut check = tokio::time::interval(std::time::Duration::from_secs(2));
    loop {
        tokio::select! {
            () = cancel.cancelled() => {
                connection.remote_ports.lock().remove(&port);
                connection.stop_remote(&forward.bind_address, port).await;
                return Ok(());
            }
            _ = check.tick() => if connection.is_closed() {
                return Err(Error::Dropped);
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_rules_live_only_in_the_temporary_table() {
        let db = Db::in_memory();
        let mut rule = save(&db, Forward {
            id: String::new(), host_id: "quick:one".into(), kind: ForwardKind::Local,
            bind_address: "127.0.0.1".into(), bind_port: 8080,
            target_address: "localhost".into(), target_port: 80,
        }).unwrap();
        assert!(list(&db, "quick:two").unwrap().is_empty());
        rule.bind_port = 8081;
        save(&db, rule.clone()).unwrap();
        assert_eq!(list(&db, "quick:one").unwrap(), [rule.clone()]);
        assert_eq!(get(&db, &rule.id).unwrap(), rule);
        let count: u32 = db.conn().query_row("SELECT count(*) FROM forwards", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0);
        delete(&db, &rule.id).unwrap();
        assert!(list(&db, "quick:one").unwrap().is_empty());
    }
}
