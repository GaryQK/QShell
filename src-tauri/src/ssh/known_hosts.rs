use rusqlite::params;
use serde::Serialize;

use crate::{
    db::{now_ms, Db},
    error::Result,
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownHost {
    pub address: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint: String,
    pub added_at: i64,
    #[serde(skip)]
    pub public_key: String,
}

pub enum Verdict {
    Trusted,
    Unknown,
    /// Holds the fingerprints that were trusted before.
    Changed(Vec<String>),
}

fn normalize(address: &str) -> String {
    address.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase()
}

pub fn list(db: &Db) -> Result<Vec<KnownHost>> {
    let conn = db.conn();
    let mut stmt = conn.prepare(
        "SELECT address, port, algorithm, fingerprint, added_at, public_key
         FROM known_hosts ORDER BY address, port",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(KnownHost {
                address: r.get(0)?,
                port: r.get(1)?,
                algorithm: r.get(2)?,
                fingerprint: r.get(3)?,
                added_at: r.get(4)?,
                public_key: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

fn known(db: &Db, address: &str, port: u16) -> Result<Vec<KnownHost>> {
    let address = normalize(address);
    Ok(list(db)?.into_iter().filter(|k| k.address == address && k.port == port).collect())
}

/// Algorithms already trusted for this host, so negotiation can prefer them.
pub fn algorithms(db: &Db, address: &str, port: u16) -> Result<Vec<String>> {
    Ok(known(db, address, port)?.into_iter().map(|k| k.algorithm).collect())
}

pub fn check(db: &Db, address: &str, port: u16, public_key: &str) -> Result<Verdict> {
    let known = known(db, address, port)?;
    if known.is_empty() {
        return Ok(Verdict::Unknown);
    }
    if known.iter().any(|k| k.public_key == public_key) {
        return Ok(Verdict::Trusted);
    }
    // An unfamiliar algorithm counts as a change too. Otherwise an attacker
    // could dodge the warning by offering a different key type.
    Ok(Verdict::Changed(known.into_iter().map(|k| k.fingerprint).collect()))
}

/// Trusts a key, replacing whatever was trusted for this host before.
pub fn trust(
    db: &Db,
    address: &str,
    port: u16,
    algorithm: &str,
    public_key: &str,
    fingerprint: &str,
) -> Result<()> {
    let address = normalize(address);
    let mut conn = db.conn();
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM known_hosts WHERE address = ?1 AND port = ?2", params![address, port])?;
    tx.execute(
        "INSERT INTO known_hosts (address, port, algorithm, public_key, fingerprint, added_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![address, port, algorithm, public_key, fingerprint, now_ms()],
    )?;
    tx.commit()?;
    Ok(())
}

pub fn forget(db: &Db, address: &str, port: u16) -> Result<()> {
    db.conn().execute(
        "DELETE FROM known_hosts WHERE address = ?1 AND port = ?2",
        params![normalize(address), port],
    )?;
    Ok(())
}
