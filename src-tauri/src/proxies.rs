use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::{
    db::{meta_get, meta_set, now_ms, Db},
    error::{Error, Result},
    vault::Vault,
};

const META_DEFAULT: &str = "default_proxy";
const META_APPROVED: &str = "approved_commands";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyKind {
    Socks5,
    Socks4a,
    Http,
    /// `address` holds a command whose stdin and stdout carry the connection,
    /// like OpenSSH's ProxyCommand. Desktop only.
    Command,
}

impl ProxyKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Socks5 => "socks5",
            Self::Socks4a => "socks4a",
            Self::Http => "http",
            Self::Command => "command",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "socks4a" => Self::Socks4a,
            "http" => Self::Http,
            "command" => Self::Command,
            _ => Self::Socks5,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proxy {
    pub id: String,
    pub name: String,
    pub kind: ProxyKind,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub has_password: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyInput {
    pub id: Option<String>,
    #[serde(default)]
    pub name: String,
    pub kind: ProxyKind,
    pub address: String,
    pub port: u16,
    #[serde(default)]
    pub username: String,
    /// Absent keeps the stored password; an empty string clears it.
    #[serde(default)]
    pub password: Option<String>,
}

const COLUMNS: &str = "id, name, kind, address, port, username, secret IS NOT NULL";

fn from_row(row: &Row) -> rusqlite::Result<Proxy> {
    Ok(Proxy {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: ProxyKind::parse(&row.get::<_, String>(2)?),
        address: row.get(3)?,
        port: row.get(4)?,
        username: row.get(5)?,
        has_password: row.get(6)?,
    })
}

fn context(id: &str) -> String {
    format!("proxy:{id}")
}

pub fn list(db: &Db) -> Result<Vec<Proxy>> {
    let conn = db.conn();
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM proxies WHERE deleted_at IS NULL ORDER BY name COLLATE NOCASE"
    ))?;
    let proxies = stmt.query_map([], from_row)?.collect::<rusqlite::Result<_>>()?;
    Ok(proxies)
}

pub fn get(db: &Db, id: &str) -> Result<Proxy> {
    db.conn()
        .query_row(
            &format!("SELECT {COLUMNS} FROM proxies WHERE id = ?1 AND deleted_at IS NULL"),
            [id],
            from_row,
        )
        .optional()?
        .ok_or(Error::NotFound("proxy"))
}

pub fn password(db: &Db, vault: &Vault, id: &str) -> Result<Option<String>> {
    let sealed: Option<Vec<u8>> = db
        .conn()
        .query_row(
            "SELECT secret FROM proxies WHERE id = ?1 AND deleted_at IS NULL",
            [id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Error::NotFound("proxy"))?;
    sealed.map(|s| vault.decrypt(&context(id), &s)).transpose()
}

pub fn save(db: &Db, vault: &Vault, input: ProxyInput) -> Result<Proxy> {
    let address = input.address.trim();
    let command = input.kind == ProxyKind::Command;
    let bad = |c: char| c.is_control() || (c.is_whitespace() && !command);
    if address.is_empty() || address.chars().any(bad) {
        return Err(Error::Invalid("enter a valid proxy address".into()));
    }
    if input.port == 0 && !command {
        return Err(Error::Invalid("the port must be between 1 and 65535".into()));
    }
    let id = match input.id {
        Some(id) => get(db, &id)?.id,
        None => uuid::Uuid::new_v4().to_string(),
    };
    let sealed = match input.password.as_deref() {
        None => None,
        Some("") => Some(None),
        Some(value) => Some(Some(vault.encrypt(&context(&id), &value)?)),
    };
    let name = match input.name.trim() {
        "" if command => address.chars().take(40).collect(),
        "" => format!("{address}:{}", input.port),
        name => name.to_owned(),
    };
    {
        let mut conn = db.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO proxies (id, name, kind, address, port, username, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, kind = excluded.kind,
                address = excluded.address, port = excluded.port,
                username = excluded.username, updated_at = excluded.updated_at",
            params![
                id, name, input.kind.as_str(), address, input.port, input.username.trim(), now_ms()
            ],
        )?;
        if let Some(sealed) = sealed {
            tx.execute("UPDATE proxies SET secret = ?2 WHERE id = ?1", params![id, sealed])?;
        }
        tx.commit()?;
    }
    if command {
        // Typed here, so there is nothing left to ask.
        approve(db, address)?;
    }
    get(db, &id)
}

fn fingerprint(command: &str) -> String {
    ring::digest::digest(&ring::digest::SHA256, command.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn approved(db: &Db) -> Result<Vec<String>> {
    let stored = meta_get(&db.conn(), META_APPROVED)?;
    Ok(stored.map(|raw| serde_json::from_slice(&raw)).transpose()?.unwrap_or_default())
}

/// Whether this exact command may run on this device. Proxies also arrive by
/// sync, import and pairing, and those must not start programs unseen. The
/// approval is therefore never synced.
pub fn is_approved(db: &Db, command: &str) -> Result<bool> {
    Ok(approved(db)?.contains(&fingerprint(command)))
}

pub fn approve(db: &Db, command: &str) -> Result<()> {
    let mut commands = approved(db)?;
    let new = fingerprint(command);
    if !commands.contains(&new) {
        commands.push(new);
        meta_set(&db.conn(), META_APPROVED, &serde_json::to_vec(&commands)?)?;
    }
    Ok(())
}

/// Refuses while hosts still use the proxy. Falling back to a direct connection
/// silently could expose traffic the user meant to route elsewhere.
pub fn delete(db: &Db, id: &str) -> Result<()> {
    let conn = db.conn();
    let used: i64 = conn.query_row(
        "SELECT COUNT(*) FROM hosts WHERE proxy = ?1 AND deleted_at IS NULL",
        [id],
        |r| r.get(0),
    )?;
    if used > 0 || meta_get(&conn, META_DEFAULT)?.as_deref() == Some(id.as_bytes()) {
        return Err(Error::Invalid("this proxy is still in use".into()));
    }
    let changed = conn.execute(
        "UPDATE proxies SET deleted_at = ?2, updated_at = ?2, secret = NULL
         WHERE id = ?1 AND deleted_at IS NULL",
        params![id, now_ms()],
    )?;
    if changed == 0 {
        return Err(Error::NotFound("proxy"));
    }
    Ok(())
}

pub fn default_id(db: &Db) -> Result<Option<String>> {
    Ok(meta_get(&db.conn(), META_DEFAULT)?
        .and_then(|raw| String::from_utf8(raw).ok())
        .filter(|id| !id.is_empty()))
}

pub fn set_default(db: &Db, id: Option<&str>) -> Result<()> {
    if let Some(id) = id {
        get(db, id)?;
    }
    meta_set(&db.conn(), META_DEFAULT, id.unwrap_or("").as_bytes())
}

/// Resolves a host's proxy setting to a concrete proxy, or `None` for direct.
pub fn resolve(db: &Db, setting: &str) -> Result<Option<Proxy>> {
    match setting {
        "direct" => Ok(None),
        "inherit" | "" => default_id(db)?.map(|id| get(db, &id)).transpose(),
        id => get(db, id).map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::open_vault;

    fn input() -> ProxyInput {
        ProxyInput {
            id: None,
            name: String::new(),
            kind: ProxyKind::Socks5,
            address: "127.0.0.1".into(),
            port: 1080,
            username: "me".into(),
            password: Some("proxy-pass".into()),
        }
    }

    #[test]
    fn resolves_default_direct_and_explicit() {
        let db = Db::in_memory();
        let vault = open_vault(&db);
        let proxy = save(&db, &vault, input()).unwrap();
        assert_eq!(proxy.name, "127.0.0.1:1080");
        assert_eq!(password(&db, &vault, &proxy.id).unwrap().as_deref(), Some("proxy-pass"));

        assert!(resolve(&db, "inherit").unwrap().is_none());
        set_default(&db, Some(&proxy.id)).unwrap();
        assert_eq!(resolve(&db, "inherit").unwrap().unwrap().id, proxy.id);
        assert!(resolve(&db, "direct").unwrap().is_none());
        assert_eq!(resolve(&db, &proxy.id).unwrap().unwrap().id, proxy.id);
        assert!(resolve(&db, "missing").is_err(), "must not fall back to direct");
    }

    #[test]
    fn a_proxy_in_use_cannot_be_deleted() {
        let db = Db::in_memory();
        let vault = open_vault(&db);
        let id = save(&db, &vault, input()).unwrap().id;
        set_default(&db, Some(&id)).unwrap();
        assert!(delete(&db, &id).is_err());
        set_default(&db, None).unwrap();
        delete(&db, &id).unwrap();
        assert!(list(&db).unwrap().is_empty());
    }
}
