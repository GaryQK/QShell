use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::{
    db::{now_ms, Db},
    error::{Error, Result},
    vault::Vault,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthKind {
    Password,
    Key,
    Agent,
    /// Prompt on every connection and store nothing.
    Ask,
}

impl AuthKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Key => "key",
            Self::Agent => "agent",
            Self::Ask => "ask",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "password" => Self::Password,
            "key" => Self::Key,
            "agent" => Self::Agent,
            _ => Self::Ask,
        }
    }
}

/// Decrypted credentials. These stay in the backend and are never returned to
/// the webview.
#[derive(Default, Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct HostSecret {
    pub password: Option<String>,
    pub private_key: Option<String>,
    pub passphrase: Option<String>,
}

impl HostSecret {
    pub fn new(password: Option<String>, private_key: Option<String>) -> Self {
        Self { password, private_key, passphrase: None }
    }

    fn is_empty(&self) -> bool {
        self.password.is_none() && self.private_key.is_none() && self.passphrase.is_none()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Host {
    pub id: String,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub auth: AuthKind,
    pub group: String,
    pub tags: Vec<String>,
    pub note: String,
    pub favorite: bool,
    /// `inherit`, `direct`, or a proxy id.
    pub proxy: String,
    pub jump_host_id: Option<String>,
    pub has_secret: bool,
    pub last_used_at: Option<i64>,
}

/// Snapshot of a saved destination, without credentials. A batch or reconnect
/// must not silently follow an edit made after the destination was chosen.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedTarget {
    pub id: String,
    pub name: String,
    pub address: String,
    pub username: String,
    pub port: u16,
    pub proxy: String,
    pub jump_host_id: Option<String>,
}
impl SavedTarget {
    pub fn check(&self, db: &Db) -> Result<()> {
        let host = get(db, &self.id)?;
        if host.name != self.name
            || host.address != self.address
            || host.username != self.username
            || host.port != self.port
            || host.proxy != self.proxy
            || host.jump_host_id != self.jump_host_id
        {
            return Err(Error::MonitorChanged);
        }
        Ok(())
    }
}
fn default_proxy() -> String {
    "inherit".into()
}

/// For each secret field: absent keeps the stored value, an empty string
/// clears it, and anything else replaces it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostInput {
    pub id: Option<String>,
    #[serde(default)]
    pub name: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub auth: AuthKind,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default = "default_proxy")]
    pub proxy: String,
    #[serde(default)]
    pub jump_host_id: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub private_key: Option<String>,
    #[serde(default)]
    pub passphrase: Option<String>,
}

const COLUMNS: &str = "id, name, address, port, username, auth, group_name, tags, note, \
                       favorite, proxy, jump_host_id, secret IS NOT NULL, last_used_at";

fn from_row(row: &Row) -> rusqlite::Result<Host> {
    Ok(Host {
        id: row.get(0)?,
        name: row.get(1)?,
        address: row.get(2)?,
        port: row.get(3)?,
        username: row.get(4)?,
        auth: AuthKind::parse(&row.get::<_, String>(5)?),
        group: row.get(6)?,
        tags: serde_json::from_str(&row.get::<_, String>(7)?).unwrap_or_default(),
        note: row.get(8)?,
        favorite: row.get(9)?,
        proxy: row.get(10)?,
        jump_host_id: row.get(11)?,
        has_secret: row.get(12)?,
        last_used_at: row.get(13)?,
    })
}

fn context(id: &str) -> String {
    format!("host:{id}")
}

pub fn list(db: &Db) -> Result<Vec<Host>> {
    let conn = db.conn();
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM hosts WHERE deleted_at IS NULL
         ORDER BY favorite DESC, group_name, name COLLATE NOCASE"
    ))?;
    let hosts = stmt.query_map([], from_row)?.collect::<rusqlite::Result<_>>()?;
    Ok(hosts)
}

pub fn get(db: &Db, id: &str) -> Result<Host> {
    db.conn()
        .query_row(
            &format!("SELECT {COLUMNS} FROM hosts WHERE id = ?1 AND deleted_at IS NULL"),
            [id],
            from_row,
        )
        .optional()?
        .ok_or(Error::NotFound("host"))
}

pub fn secret(db: &Db, vault: &Vault, id: &str) -> Result<HostSecret> {
    let sealed: Option<Vec<u8>> = db
        .conn()
        .query_row(
            "SELECT secret FROM hosts WHERE id = ?1 AND deleted_at IS NULL",
            [id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Error::NotFound("host"))?;
    match sealed {
        Some(sealed) => vault.decrypt(&context(id), &sealed),
        None => Ok(HostSecret::default()),
    }
}

fn merge(slot: &mut Option<String>, change: Option<String>) {
    if let Some(value) = change {
        *slot = (!value.is_empty()).then_some(value);
    }
}

/// Walks the jump chain to reject loops, which could never connect.
fn check_jump_chain(db: &Db, id: &str, first: Option<&str>) -> Result<()> {
    let mut seen = vec![id.to_owned()];
    let mut next = first.map(str::to_owned);
    while let Some(current) = next {
        if seen.contains(&current) {
            return Err(Error::Invalid("jump hosts must not form a loop".into()));
        }
        next = get(db, &current)?.jump_host_id;
        seen.push(current);
    }
    Ok(())
}

pub fn save(db: &Db, vault: &Vault, mut input: HostInput) -> Result<Host> {
    let address = input.address.trim().to_owned();
    let username = input.username.trim().to_owned();
    if address.is_empty() || address.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Error::Invalid("enter a valid address".into()));
    }
    if input.port == 0 {
        return Err(Error::Invalid("the port must be between 1 and 65535".into()));
    }
    let jump = input.jump_host_id.take().filter(|v| !v.is_empty());
    let existing = input.id.take();
    let id = existing.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    check_jump_chain(db, &id, jump.as_deref())?;

    let touches_secret =
        input.password.is_some() || input.private_key.is_some() || input.passphrase.is_some();
    let sealed = if touches_secret || input.auth == AuthKind::Ask {
        let mut secret = match (&existing, input.auth) {
            (Some(id), auth) if auth != AuthKind::Ask => self::secret(db, vault, id)?,
            _ => HostSecret::default(),
        };
        if input.auth != AuthKind::Ask {
            merge(&mut secret.password, input.password.take());
            merge(&mut secret.private_key, input.private_key.take());
            merge(&mut secret.passphrase, input.passphrase.take());
        }
        let sealed = if secret.is_empty() {
            None
        } else {
            Some(vault.encrypt(&context(&id), &secret)?)
        };
        Some(sealed)
    } else {
        None
    };

    let name = match input.name.trim() {
        "" => address.clone(),
        name => name.to_owned(),
    };
    let mut tags: Vec<String> = Vec::new();
    for tag in input.tags.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
        if !tags.iter().any(|t| t == tag) {
            tags.push(tag.to_owned());
        }
    }
    let tags = serde_json::to_string(&tags)?;
    let now = now_ms();

    {
        let mut conn = db.conn();
        let tx = conn.transaction()?;
        if existing.is_some() {
            let changed = tx.execute(
                "UPDATE hosts SET name = ?2, address = ?3, port = ?4, username = ?5, auth = ?6,
                    group_name = ?7, tags = ?8, note = ?9, favorite = ?10, proxy = ?11,
                    jump_host_id = ?12, updated_at = ?13
                 WHERE id = ?1 AND deleted_at IS NULL",
                params![
                    id, name, address, input.port, username, input.auth.as_str(),
                    input.group.trim(), tags, input.note, input.favorite, input.proxy, jump, now
                ],
            )?;
            if changed == 0 {
                return Err(Error::NotFound("host"));
            }
        } else {
            tx.execute(
                "INSERT INTO hosts (id, name, address, port, username, auth, group_name, tags,
                    note, favorite, proxy, jump_host_id, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
                params![
                    id, name, address, input.port, username, input.auth.as_str(),
                    input.group.trim(), tags, input.note, input.favorite, input.proxy, jump, now
                ],
            )?;
        }
        if let Some(sealed) = sealed {
            tx.execute("UPDATE hosts SET secret = ?2 WHERE id = ?1", params![id, sealed])?;
        }
        tx.commit()?;
    }
    get(db, &id)
}

pub fn set_favorite(db: &Db, id: &str, favorite: bool) -> Result<()> {
    let changed = db.conn().execute(
        "UPDATE hosts SET favorite = ?2, updated_at = ?3 WHERE id = ?1 AND deleted_at IS NULL",
        params![id, favorite, now_ms()],
    )?;
    if changed == 0 {
        return Err(Error::NotFound("host"));
    }
    Ok(())
}

/// Records the last use. Not a user edit, so `updated_at` stays untouched.
pub fn touch(db: &Db, id: &str) -> Result<()> {
    db.conn()
        .execute("UPDATE hosts SET last_used_at = ?2 WHERE id = ?1", params![id, now_ms()])?;
    Ok(())
}

pub fn set_jump(db: &Db, id: &str, jump_id: &str) -> Result<()> {
    check_jump_chain(db, id, Some(jump_id))?;
    db.conn().execute(
        "UPDATE hosts SET jump_host_id = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, jump_id, now_ms()],
    )?;
    Ok(())
}

/// Leaves a tombstone for sync but wipes the credentials at once.
pub fn delete(db: &Db, id: &str) -> Result<()> {
    let mut conn = db.conn();
    let tx = conn.transaction()?;
    let now = now_ms();
    let changed = tx.execute(
        "UPDATE hosts SET deleted_at = ?2, updated_at = ?2, secret = NULL, note = ''
         WHERE id = ?1 AND deleted_at IS NULL",
        params![id, now],
    )?;
    if changed == 0 {
        return Err(Error::NotFound("host"));
    }
    tx.execute(
        "UPDATE hosts SET jump_host_id = NULL, updated_at = ?2 WHERE jump_host_id = ?1",
        params![id, now],
    )?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::open_vault;

    fn input(address: &str) -> HostInput {
        serde_json::from_value(serde_json::json!({
            "address": address, "port": 22, "username": "root", "auth": "password"
        }))
        .unwrap()
    }

    #[test]
    fn secrets_are_encrypted_at_rest_and_not_serialized() {
        let db = Db::in_memory();
        let vault = open_vault(&db);
        let mut new = input("10.0.0.1");
        new.password = Some("hunter2-plain".into());
        let host = save(&db, &vault, new).unwrap();
        assert!(host.has_secret);
        assert!(!serde_json::to_string(&host).unwrap().contains("hunter2"));

        let raw: Vec<u8> = db
            .conn()
            .query_row("SELECT secret FROM hosts", [], |r| r.get(0))
            .unwrap();
        assert!(!raw.windows(7).any(|w| w == b"hunter2"));
        let secret = secret(&db, &vault, &host.id).unwrap();
        assert_eq!(secret.password.as_deref(), Some("hunter2-plain"));
    }

    #[test]
    fn editing_keeps_replaces_or_clears_the_secret() {
        let db = Db::in_memory();
        let vault = open_vault(&db);
        let mut new = input("10.0.0.1");
        new.password = Some("one".into());
        let id = save(&db, &vault, new).unwrap().id;

        for (change, expected) in
            [(None, Some("one")), (Some("two"), Some("two")), (Some(""), None)]
        {
            let mut edit = input("10.0.0.2");
            edit.id = Some(id.clone());
            edit.password = change.map(Into::into);
            save(&db, &vault, edit).unwrap();
            assert_eq!(secret(&db, &vault, &id).unwrap().password.as_deref(), expected);
        }
    }

    #[test]
    fn switching_to_ask_forgets_the_stored_secret() {
        let db = Db::in_memory();
        let vault = open_vault(&db);
        let mut new = input("10.0.0.1");
        new.password = Some("one".into());
        let id = save(&db, &vault, new).unwrap().id;
        let mut edit = input("10.0.0.1");
        edit.id = Some(id);
        edit.auth = AuthKind::Ask;
        assert!(!save(&db, &vault, edit).unwrap().has_secret);
    }

    #[test]
    fn jump_loops_are_rejected() {
        let db = Db::in_memory();
        let vault = open_vault(&db);
        let a = save(&db, &vault, input("a")).unwrap().id;
        let mut b = input("b");
        b.jump_host_id = Some(a.clone());
        let b = save(&db, &vault, b).unwrap().id;
        let mut edit = input("a");
        edit.id = Some(a.clone());
        edit.jump_host_id = Some(b.clone());
        assert!(save(&db, &vault, edit).is_err());

        delete(&db, &a).unwrap();
        assert!(get(&db, &b).unwrap().jump_host_id.is_none());
        assert_eq!(list(&db).unwrap().len(), 1);
    }

    #[test]
    fn rejects_bad_addresses() {
        let db = Db::in_memory();
        let vault = open_vault(&db);
        assert!(save(&db, &vault, input("  ")).is_err());
        assert!(save(&db, &vault, input("a b")).is_err());
    }
}
