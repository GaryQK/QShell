pub mod client;
pub mod dial;
pub mod forward;
pub mod known_hosts;
pub mod prompt;
pub mod terminal;

#[cfg(test)]
mod integration;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
};

use client::{connect, Connection, Route, Target};
use dial::ProxyEndpoint;
use prompt::Prompter;

use crate::{
    db::Db,
    error::{Error, Result},
    hosts::{self, AuthKind, HostSecret},
    proxies::{self, Proxy, ProxyKind},
    vault::Vault,
};

type Slot = Arc<tokio::sync::Mutex<Weak<Connection>>>;

/// Shares one connection per target between terminals, files and panels.
/// Entries are weak: a connection closes when its last user goes away.
#[derive(Default)]
pub struct Sessions {
    slots: Mutex<HashMap<String, Slot>>,
    /// Unsaved quick-connect targets, kept in memory only.
    quick: Mutex<HashMap<String, Target>>,
}

pub fn endpoint(db: &Db, vault: &Vault, proxy: &Proxy) -> Result<ProxyEndpoint> {
    Ok(ProxyEndpoint {
        kind: proxy.kind,
        address: proxy.address.clone(),
        port: proxy.port,
        username: proxy.username.clone(),
        password: proxies::password(db, vault, &proxy.id)?.unwrap_or_default(),
        approved: proxy.kind != ProxyKind::Command || proxies::is_approved(db, &proxy.address)?,
    })
}

/// Parses `[user@]host[:port]`, including bracketed and bare IPv6 addresses.
pub fn parse_address(input: &str) -> Result<(String, String, u16)> {
    let input = input.trim();
    let input = input.strip_prefix("ssh://").unwrap_or(input).trim_end_matches('/');
    let (user, rest) = match input.rsplit_once('@') {
        Some((user, rest)) => (user, rest),
        None => ("root", input),
    };
    let invalid = || Error::Invalid("enter an address such as root@192.168.1.10:22".into());
    let (host, port) = if let Some(rest) = rest.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or_else(invalid)?;
        match tail.strip_prefix(':') {
            Some(port) => (host, port.parse().map_err(|_| invalid())?),
            None if tail.is_empty() => (host, 22),
            None => return Err(invalid()),
        }
    } else {
        match rest.split_once(':') {
            Some((host, port)) if !port.contains(':') => {
                (host, port.parse().map_err(|_| invalid())?)
            }
            _ => (rest, 22),
        }
    };
    if user.is_empty() || host.is_empty() || port == 0 || host.contains(char::is_whitespace) {
        return Err(invalid());
    }
    Ok((user.into(), host.into(), port))
}

impl Sessions {
    pub fn add_quick(&self, address: &str, password: Option<String>) -> Result<(String, String)> {
        let (username, address, port) = parse_address(address)?;
        let label = format!("{username}@{address}");
        let id = format!("quick:{}", uuid::Uuid::new_v4());
        let password = password.filter(|p| !p.is_empty());
        let target = Target {
            label: label.clone(),
            address,
            port,
            username,
            auth: AuthKind::Password,
            secret: HostSecret::new(password, None),
        };
        self.quick.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), target);
        Ok((id, label))
    }

    pub fn route(&self, db: &Db, vault: &Vault, id: &str) -> Result<Route> {
        if id.starts_with("quick:") {
            let quick = self.quick.lock().unwrap_or_else(|e| e.into_inner());
            let hop = quick.get(id).cloned().ok_or(Error::NotFound("host"))?;
            let proxy = proxies::resolve(db, "inherit")?;
            let proxy = proxy.map(|p| endpoint(db, vault, &p)).transpose()?;
            return Ok(Route { proxy, hops: vec![hop] });
        }
        let mut hops = vec![];
        let mut seen: Vec<String> = vec![];
        let mut next = Some(id.to_owned());
        let mut proxy_setting = String::new();
        while let Some(current) = next {
            if seen.contains(&current) {
                return Err(Error::Invalid("jump hosts must not form a loop".into()));
            }
            let host = hosts::get(db, &current)?;
            hops.push(Target {
                label: host.name,
                address: host.address,
                port: host.port,
                username: host.username,
                auth: host.auth,
                secret: hosts::secret(db, vault, &current)?,
            });
            proxy_setting = host.proxy;
            next = host.jump_host_id;
            seen.push(current);
        }
        hops.reverse();
        let proxy = proxies::resolve(db, &proxy_setting)?;
        let proxy = proxy.map(|p| endpoint(db, vault, &p)).transpose()?;
        Ok(Route { proxy, hops })
    }

    /// Returns the live connection for a target or opens one. Concurrent
    /// callers wait for the same attempt, so the user is prompted only once.
    pub async fn get(
        &self,
        db: &Arc<Db>,
        vault: &Vault,
        prompter: Arc<dyn Prompter>,
        id: &str,
    ) -> Result<Arc<Connection>> {
        let slot = {
            let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
            slots.entry(id.to_owned()).or_default().clone()
        };
        let mut slot = slot.lock().await;
        if let Some(connection) = slot.upgrade().filter(|c| !c.is_closed()) {
            return Ok(connection);
        }
        let route = self.route(db, vault, id)?;
        let connection = connect(db.clone(), prompter, route).await?;
        *slot = Arc::downgrade(&connection);
        Ok(connection)
    }

    /// Opens a channel, falling back to a separate connection when the server
    /// limits how many sessions one connection may carry.
    pub async fn open_session(
        &self,
        db: &Arc<Db>,
        vault: &Vault,
        prompter: Arc<dyn Prompter>,
        id: &str,
    ) -> Result<(Arc<Connection>, russh::Channel<russh::client::Msg>)> {
        let shared = self.get(db, vault, prompter.clone(), id).await?;
        if let Ok(channel) = shared.open_session().await {
            return Ok((shared, channel));
        }
        let connection = connect(db.clone(), prompter, self.route(db, vault, id)?).await?;
        let channel = connection.open_session().await?;
        Ok((connection, channel))
    }
}

#[cfg(test)]
mod tests {
    use super::parse_address;

    #[test]
    fn parses_quick_connect_addresses() {
        let ok = |input: &str| parse_address(input).unwrap();
        assert_eq!(ok("me@example.com:2222"), ("me".into(), "example.com".into(), 2222));
        assert_eq!(ok(" 10.0.0.1 "), ("root".into(), "10.0.0.1".into(), 22));
        assert_eq!(ok("a@[::1]:2200"), ("a".into(), "::1".into(), 2200));
        assert_eq!(ok("fe80::1"), ("root".into(), "fe80::1".into(), 22));
        assert_eq!(ok("ssh://a@b/"), ("a".into(), "b".into(), 22));
        assert_eq!(ok("a@corp@host"), ("a@corp".into(), "host".into(), 22));
        for bad in ["", "@host", "host:0", "host:99999", "[::1", "a b"] {
            assert!(parse_address(bad).is_err(), "{bad:?}");
        }
    }
}
