//! End-to-end encrypted sync.
//!
//! Everything is packed into one file, encrypted with a key derived from the
//! user's sync passphrase before it leaves the device. Devices merge record by
//! record; the newest edit wins and deletions travel as tombstones.

pub mod store;

use rusqlite::{params, Connection, Transaction};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;

use crate::{
    db::{meta_get, meta_set, now_ms, Db},
    error::{Error, Result},
    hosts::HostSecret,
    vault::{open, seal, Kdf, Vault},
};

pub const FILE_NAME: &str = "qshell-sync.json";
const FORMAT: &str = "qshell-sync";
const VERSION: u32 = 1;
const AAD: &[u8] = b"qshell/sync/v1";
/// Long enough for devices that are rarely used to learn about deletions.
const KEEP_TOMBSTONES_MS: i64 = 365 * 24 * 3600 * 1000;
const META_SETTINGS: &str = "settings";
const META_CONFIG: &str = "sync_config";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub value: Value,
    pub updated_at: i64,
}

#[derive(Clone, Serialize, Deserialize)]
struct HostRecord {
    id: String,
    name: String,
    address: String,
    port: u16,
    username: String,
    auth: String,
    group: String,
    tags: String,
    note: String,
    favorite: bool,
    proxy: String,
    jump_host_id: Option<String>,
    secret: Option<HostSecret>,
    created_at: i64,
    updated_at: i64,
    deleted_at: Option<i64>,
}

#[derive(Clone, Serialize, Deserialize)]
struct ProxyRecord {
    id: String,
    name: String,
    kind: String,
    address: String,
    port: u16,
    username: String,
    password: Option<String>,
    updated_at: i64,
    deleted_at: Option<i64>,
}

#[derive(Clone, Serialize, Deserialize)]
struct SnippetRecord {
    id: String,
    title: String,
    command: String,
    updated_at: i64,
    deleted_at: Option<i64>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Payload {
    hosts: Vec<HostRecord>,
    proxies: Vec<ProxyRecord>,
    snippets: Vec<SnippetRecord>,
    settings: Option<Settings>,
}

trait Record: Serialize + Clone {
    fn id(&self) -> &str;
    fn updated_at(&self) -> i64;
    fn deleted_at(&self) -> Option<i64>;
}

macro_rules! record {
    ($($kind:ty),*) => {$(
        impl Record for $kind {
            fn id(&self) -> &str { &self.id }
            fn updated_at(&self) -> i64 { self.updated_at }
            fn deleted_at(&self) -> Option<i64> { self.deleted_at }
        }
    )*};
}
record!(HostRecord, ProxyRecord, SnippetRecord);

/// Every device must pick the same winner, whichever side it calls "local".
/// Ties are settled by deletion first and then by content.
fn wins<T: Record>(candidate: &T, current: &T) -> bool {
    let rank = |r: &T| {
        (r.updated_at(), r.deleted_at().is_some(), serde_json::to_string(r).unwrap_or_default())
    };
    rank(candidate) > rank(current)
}

/// Returns the records from `remote` that should replace local ones.
fn incoming<T: Record>(local: &[T], remote: Vec<T>) -> Vec<T> {
    remote
        .into_iter()
        .filter(|r| match local.iter().find(|l| l.id() == r.id()) {
            Some(l) => wins(r, l),
            None => r.deleted_at().is_none(),
        })
        .collect()
}

fn settings_in(conn: &Connection) -> Result<Option<Settings>> {
    meta_get(conn, META_SETTINGS)?
        .map(|raw| serde_json::from_slice(&raw).map_err(Into::into))
        .transpose()
}

pub fn read_settings(db: &Db) -> Result<Option<Settings>> {
    settings_in(&db.conn())
}

pub fn write_settings(db: &Db, value: Value) -> Result<()> {
    let settings = Settings { value, updated_at: now_ms() };
    meta_set(&db.conn(), META_SETTINGS, &serde_json::to_vec(&settings)?)
}

/// Collects local data with its secrets decrypted. The result must only leave
/// this module through [`encode`].
pub fn collect(db: &Db, vault: &Vault, with_settings: bool) -> Result<Payload> {
    let cutoff = now_ms() - KEEP_TOMBSTONES_MS;
    let conn = db.conn();
    conn.execute("DELETE FROM hosts WHERE deleted_at < ?1", [cutoff])?;
    conn.execute("DELETE FROM proxies WHERE deleted_at < ?1", [cutoff])?;
    conn.execute("DELETE FROM snippets WHERE deleted_at < ?1", [cutoff])?;

    let mut stmt = conn.prepare(
        "SELECT id, name, address, port, username, auth, group_name, tags, note, favorite, proxy,
                jump_host_id, created_at, updated_at, deleted_at, secret FROM hosts ORDER BY id",
    )?;
    let rows: Vec<(HostRecord, Option<Vec<u8>>)> = stmt
        .query_map([], |r| {
            Ok((
                HostRecord {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    address: r.get(2)?,
                    port: r.get(3)?,
                    username: r.get(4)?,
                    auth: r.get(5)?,
                    group: r.get(6)?,
                    tags: r.get(7)?,
                    note: r.get(8)?,
                    favorite: r.get(9)?,
                    proxy: r.get(10)?,
                    jump_host_id: r.get(11)?,
                    created_at: r.get(12)?,
                    updated_at: r.get(13)?,
                    deleted_at: r.get(14)?,
                    secret: None,
                },
                r.get(15)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut hosts = vec![];
    for (mut host, sealed) in rows {
        if let Some(sealed) = sealed {
            host.secret = Some(vault.decrypt(&format!("host:{}", host.id), &sealed)?);
        }
        hosts.push(host);
    }

    let mut stmt = conn.prepare(
        "SELECT id, name, kind, address, port, username, updated_at, deleted_at, secret
         FROM proxies ORDER BY id",
    )?;
    let rows: Vec<(ProxyRecord, Option<Vec<u8>>)> = stmt
        .query_map([], |r| {
            Ok((
                ProxyRecord {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    kind: r.get(2)?,
                    address: r.get(3)?,
                    port: r.get(4)?,
                    username: r.get(5)?,
                    updated_at: r.get(6)?,
                    deleted_at: r.get(7)?,
                    password: None,
                },
                r.get(8)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut proxies = vec![];
    for (mut proxy, sealed) in rows {
        if let Some(sealed) = sealed {
            proxy.password = Some(vault.decrypt(&format!("proxy:{}", proxy.id), &sealed)?);
        }
        proxies.push(proxy);
    }

    let mut stmt = conn
        .prepare("SELECT id, title, command, updated_at, deleted_at FROM snippets ORDER BY id")?;
    let snippets = stmt
        .query_map([], |r| {
            Ok(SnippetRecord {
                id: r.get(0)?,
                title: r.get(1)?,
                command: r.get(2)?,
                updated_at: r.get(3)?,
                deleted_at: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let settings = if with_settings { settings_in(&conn)? } else { None };
    Ok(Payload { hosts, proxies, snippets, settings })
}

fn put_host(tx: &Transaction, vault: &Vault, r: &HostRecord) -> Result<()> {
    let secret = r
        .secret
        .as_ref()
        .map(|s| vault.encrypt(&format!("host:{}", r.id), s))
        .transpose()?;
    // `last_used_at` belongs to this device and is left alone.
    tx.execute(
        "INSERT INTO hosts (id, name, address, port, username, auth, group_name, tags, note,
            favorite, proxy, jump_host_id, created_at, updated_at, deleted_at, secret)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
         ON CONFLICT (id) DO UPDATE SET name = excluded.name, address = excluded.address,
            port = excluded.port, username = excluded.username, auth = excluded.auth,
            group_name = excluded.group_name, tags = excluded.tags, note = excluded.note,
            favorite = excluded.favorite, proxy = excluded.proxy,
            jump_host_id = excluded.jump_host_id, created_at = excluded.created_at,
            updated_at = excluded.updated_at, deleted_at = excluded.deleted_at,
            secret = excluded.secret",
        params![
            r.id, r.name, r.address, r.port, r.username, r.auth, r.group, r.tags, r.note,
            r.favorite, r.proxy, r.jump_host_id, r.created_at, r.updated_at, r.deleted_at, secret
        ],
    )?;
    Ok(())
}

fn put_proxy(tx: &Transaction, vault: &Vault, r: &ProxyRecord) -> Result<()> {
    let secret = r
        .password
        .as_ref()
        .map(|p| vault.encrypt(&format!("proxy:{}", r.id), p))
        .transpose()?;
    tx.execute(
        "INSERT INTO proxies (id, name, kind, address, port, username, updated_at, deleted_at, secret)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (id) DO UPDATE SET name = excluded.name, kind = excluded.kind,
            address = excluded.address, port = excluded.port, username = excluded.username,
            updated_at = excluded.updated_at, deleted_at = excluded.deleted_at,
            secret = excluded.secret",
        params![
            r.id, r.name, r.kind, r.address, r.port, r.username, r.updated_at, r.deleted_at, secret
        ],
    )?;
    Ok(())
}

/// Applies newer remote records and returns how many changed locally.
pub fn merge(db: &Db, vault: &Vault, remote: Payload, with_settings: bool) -> Result<usize> {
    let local = collect(db, vault, with_settings)?;
    let hosts = incoming(&local.hosts, remote.hosts);
    let proxies = incoming(&local.proxies, remote.proxies);
    let snippets = incoming(&local.snippets, remote.snippets);
    let settings = remote.settings.filter(|new| {
        with_settings && local.settings.as_ref().is_none_or(|old| new.updated_at > old.updated_at)
    });
    let changed = hosts.len() + proxies.len() + snippets.len() + usize::from(settings.is_some());

    let mut conn = db.conn();
    let tx = conn.transaction()?;
    for record in &hosts {
        put_host(&tx, vault, record)?;
    }
    for record in &proxies {
        put_proxy(&tx, vault, record)?;
    }
    for r in &snippets {
        tx.execute(
            "INSERT INTO snippets (id, title, command, updated_at, deleted_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET title = excluded.title, command = excluded.command,
                updated_at = excluded.updated_at, deleted_at = excluded.deleted_at",
            params![r.id, r.title, r.command, r.updated_at, r.deleted_at],
        )?;
    }
    if let Some(settings) = settings {
        meta_set(&tx, META_SETTINGS, &serde_json::to_vec(&settings)?)?;
    }
    tx.commit()?;
    Ok(changed)
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    format: String,
    version: u32,
    kdf: Kdf,
    data: String,
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    if !digits.len().is_multiple_of(2) {
        return None;
    }
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

pub fn encode(payload: &Payload, passphrase: &str) -> Result<Vec<u8>> {
    let plain = zeroize::Zeroizing::new(serde_json::to_vec(payload)?);
    let kdf = Kdf::generate();
    let data = to_hex(&seal(&kdf.derive(passphrase)?, AAD, &plain)?);
    let envelope = Envelope { format: FORMAT.into(), version: VERSION, kdf, data };
    Ok(serde_json::to_vec(&envelope)?)
}

pub fn decode(bytes: &[u8], passphrase: &str) -> Result<Payload> {
    let not_ours = || Error::Invalid("this is not a QShell sync file".into());
    let envelope: Envelope = serde_json::from_slice(bytes).map_err(|_| not_ours())?;
    if envelope.format != FORMAT {
        return Err(not_ours());
    }
    if envelope.version > VERSION {
        return Err(Error::Invalid("this file was made by a newer version of QShell".into()));
    }
    // The file is untrusted, and these values decide how much memory we use.
    if envelope.kdf.memory_kib > 1024 * 1024 || envelope.kdf.iterations > 16 || envelope.kdf.lanes > 8 {
        return Err(not_ours());
    }
    let sealed = from_hex(&envelope.data).ok_or_else(not_ours)?;
    let plain = open(&envelope.kdf.derive(passphrase)?, AAD, &sealed)
        .map_err(|_| Error::SyncPassphrase)?;
    Ok(serde_json::from_slice(&plain)?)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Backend {
    Off,
    Webdav { url: String, username: String, password: String, allow_invalid_certs: bool },
    Folder { path: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub backend: Backend,
    pub passphrase: String,
    pub auto: bool,
    pub settings: bool,
    pub last_sync: Option<i64>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            backend: Backend::Off,
            passphrase: String::new(),
            auto: true,
            settings: true,
            last_sync: None,
        }
    }
}

fn sealed_get<T: DeserializeOwned>(db: &Db, vault: &Vault, key: &str) -> Result<Option<T>> {
    let sealed = meta_get(&db.conn(), key)?;
    sealed.map(|s| vault.decrypt(key, &s)).transpose()
}

pub fn read_config(db: &Db, vault: &Vault) -> Result<Config> {
    Ok(sealed_get(db, vault, META_CONFIG)?.unwrap_or_default())
}

pub fn write_config(db: &Db, vault: &Vault, config: &Config) -> Result<()> {
    let sealed = vault.encrypt(META_CONFIG, config)?;
    meta_set(&db.conn(), META_CONFIG, &sealed)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{
        hosts::{self, HostInput},
        snippets::{self, Snippet},
        vault::tests::open_vault,
    };

    pub fn device() -> (Db, Vault) {
        let db = Db::in_memory();
        let vault = open_vault(&db);
        (db, vault)
    }

    pub fn add_host((db, vault): &(Db, Vault), id: Option<&str>, name: &str) -> String {
        let input: HostInput = serde_json::from_value(serde_json::json!({
            "id": id, "name": name, "address": "10.0.0.1", "port": 22, "username": "root",
            "auth": "password", "password": format!("secret-{name}")
        }))
        .unwrap();
        // Edits within one millisecond would tie.
        std::thread::sleep(std::time::Duration::from_millis(3));
        hosts::save(db, vault, input).unwrap().id
    }

    pub fn names((db, _): &(Db, Vault)) -> Vec<String> {
        hosts::list(db).unwrap().into_iter().map(|h| h.name).collect()
    }

    fn exchange(from: &(Db, Vault), to: &(Db, Vault)) -> usize {
        let file = encode(&collect(&from.0, &from.1, true).unwrap(), "pass").unwrap();
        merge(&to.0, &to.1, decode(&file, "pass").unwrap(), true).unwrap()
    }

    #[test]
    fn devices_converge_after_adds_edits_and_deletes() {
        let (a, b) = (device(), device());
        let shared = add_host(&a, None, "shared");
        let gone = add_host(&a, None, "gone");
        assert_eq!(exchange(&a, &b), 2);
        assert_eq!(hosts::secret(&b.0, &b.1, &shared).unwrap().password.as_deref(), Some("secret-shared"));

        add_host(&a, None, "from-a");
        add_host(&b, None, "from-b");
        add_host(&a, Some(&shared), "older-edit");
        add_host(&b, Some(&shared), "newer-edit");
        hosts::delete(&a.0, &gone).unwrap();
        exchange(&a, &b);
        exchange(&b, &a);
        assert_eq!(names(&a), names(&b));
        assert_eq!(names(&a), ["from-a", "from-b", "newer-edit"]);
        assert_eq!((exchange(&a, &b), exchange(&b, &a)), (0, 0), "a second round changes nothing");
    }

    #[test]
    fn a_later_edit_survives_an_earlier_delete() {
        let (a, b) = (device(), device());
        let id = add_host(&a, None, "x");
        exchange(&a, &b);
        hosts::delete(&a.0, &id).unwrap();
        add_host(&b, Some(&id), "still needed");
        exchange(&a, &b);
        exchange(&b, &a);
        assert_eq!((names(&a), names(&b)), (vec!["still needed".into()], vec!["still needed".into()]));
        assert!(hosts::get(&a.0, &id).unwrap().has_secret);
    }

    #[test]
    fn ties_are_settled_the_same_way_on_both_sides() {
        let record = |title: &str, deleted_at| SnippetRecord {
            id: "1".into(), title: title.into(), command: "c".into(), updated_at: 5, deleted_at,
        };
        let (x, y, z) = (record("x", None), record("y", None), record("x", Some(5)));
        assert_ne!(wins(&x, &y), wins(&y, &x));
        assert!(wins(&z, &y) && !wins(&y, &z));
        assert!(!wins(&x, &x.clone()));
    }

    #[test]
    fn settings_and_snippets_travel_too() {
        let (a, b) = (device(), device());
        snippets::save(&a.0, Snippet { id: String::new(), title: "".into(), command: "uptime".into() }).unwrap();
        write_settings(&a.0, serde_json::json!({ "theme": "nord" })).unwrap();
        exchange(&a, &b);
        assert_eq!(snippets::list(&b.0).unwrap()[0].title, "uptime");
        assert_eq!(read_settings(&b.0).unwrap().unwrap().value["theme"], "nord");
    }

    #[test]
    fn files_reveal_nothing_and_need_the_passphrase() {
        let a = device();
        add_host(&a, None, "very-secret-name");
        let file = encode(&collect(&a.0, &a.1, true).unwrap(), "pass").unwrap();
        let text = String::from_utf8(file.clone()).unwrap();
        assert!(!text.contains("very-secret-name") && !text.contains("10.0.0.1"));
        assert!(matches!(decode(&file, "other"), Err(Error::SyncPassphrase)));
        assert!(matches!(decode(b"{}", "pass"), Err(Error::Invalid(_))));
        let huge = text.replacen("\"memory_kib\":65536", "\"memory_kib\":4000000000", 1);
        assert!(matches!(decode(huge.as_bytes(), "pass"), Err(Error::Invalid(_))));
    }
}
