use std::{
    path::Path,
    sync::{Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::Result;

/// Each entry upgrades the schema by one version. Never edit a released entry.
const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE meta (
        key   TEXT PRIMARY KEY,
        value BLOB NOT NULL
    ) WITHOUT ROWID;

    CREATE TABLE hosts (
        id           TEXT PRIMARY KEY,
        name         TEXT NOT NULL,
        address      TEXT NOT NULL,
        port         INTEGER NOT NULL,
        username     TEXT NOT NULL,
        auth         TEXT NOT NULL,
        group_name   TEXT NOT NULL DEFAULT '',
        tags         TEXT NOT NULL DEFAULT '[]',
        note         TEXT NOT NULL DEFAULT '',
        favorite     INTEGER NOT NULL DEFAULT 0,
        proxy        TEXT NOT NULL DEFAULT 'inherit',
        jump_host_id TEXT,
        secret       BLOB,
        created_at   INTEGER NOT NULL,
        updated_at   INTEGER NOT NULL,
        deleted_at   INTEGER,
        last_used_at INTEGER
    );

    CREATE TABLE proxies (
        id         TEXT PRIMARY KEY,
        name       TEXT NOT NULL,
        kind       TEXT NOT NULL,
        address    TEXT NOT NULL,
        port       INTEGER NOT NULL,
        username   TEXT NOT NULL DEFAULT '',
        secret     BLOB,
        updated_at INTEGER NOT NULL,
        deleted_at INTEGER
    );

    CREATE TABLE known_hosts (
        address     TEXT NOT NULL,
        port        INTEGER NOT NULL,
        algorithm   TEXT NOT NULL,
        public_key  TEXT NOT NULL,
        fingerprint TEXT NOT NULL,
        added_at    INTEGER NOT NULL,
        PRIMARY KEY (address, port, algorithm)
    );

    CREATE TABLE snippets (
        id         TEXT PRIMARY KEY,
        title      TEXT NOT NULL,
        command    TEXT NOT NULL,
        updated_at INTEGER NOT NULL,
        deleted_at INTEGER
    );

    CREATE TABLE audit (
        id      INTEGER PRIMARY KEY AUTOINCREMENT,
        at      INTEGER NOT NULL,
        kind    TEXT NOT NULL,
        subject TEXT NOT NULL DEFAULT '',
        detail  TEXT NOT NULL DEFAULT ''
    );
    ",
    "
    CREATE TABLE forwards (
        id             TEXT PRIMARY KEY,
        host_id        TEXT NOT NULL,
        kind           TEXT NOT NULL,
        bind_address   TEXT NOT NULL,
        bind_port      INTEGER NOT NULL,
        target_address TEXT NOT NULL,
        target_port    INTEGER NOT NULL
    );
    ",
    "
    CREATE TABLE local_downloads (
        id TEXT PRIMARY KEY,
        sealed BLOB NOT NULL,
        committed INTEGER NOT NULL DEFAULT 0,
        digest BLOB,
        updated_at INTEGER NOT NULL
    );
    ",
    "
    CREATE TABLE local_uploads (
        id TEXT PRIMARY KEY,
        sealed BLOB NOT NULL,
        committed INTEGER NOT NULL DEFAULT 0,
        updated_at INTEGER NOT NULL
    );
    ",
    "
    CREATE TABLE local_metric_sources (target TEXT PRIMARY KEY) WITHOUT ROWID;
    CREATE TABLE local_metrics (
        target TEXT NOT NULL,
        at INTEGER NOT NULL,
        cpu REAL NOT NULL, memory REAL NOT NULL,
        rx REAL, tx REAL, reading REAL, writing REAL, temperature REAL,
        PRIMARY KEY (target, at)
    ) WITHOUT ROWID;
    CREATE INDEX local_metrics_expiry ON local_metrics(at);
    CREATE TRIGGER metrics_host_changed AFTER UPDATE ON hosts
    WHEN NEW.deleted_at IS NOT NULL OR NEW.address <> OLD.address OR NEW.port <> OLD.port OR NEW.username <> OLD.username
    BEGIN
      DELETE FROM local_metric_sources WHERE target = OLD.id;
      DELETE FROM local_metrics WHERE target = OLD.id;
    END;
    CREATE TRIGGER metrics_host_removed AFTER DELETE ON hosts BEGIN
      DELETE FROM local_metric_sources WHERE target = OLD.id;
      DELETE FROM local_metrics WHERE target = OLD.id;
    END;
    ",
    "
    CREATE TABLE local_compose_history (
        seq INTEGER PRIMARY KEY AUTOINCREMENT,
        target TEXT NOT NULL, scope TEXT NOT NULL, at INTEGER NOT NULL,
        id TEXT NOT NULL UNIQUE, sealed BLOB NOT NULL
    );
    CREATE INDEX compose_scope ON local_compose_history(scope, seq);
    CREATE TRIGGER compose_host_changed AFTER UPDATE ON hosts
    WHEN NEW.deleted_at IS NOT NULL OR NEW.address <> OLD.address OR NEW.port <> OLD.port OR NEW.username <> OLD.username
    BEGIN
      DELETE FROM local_compose_history WHERE target = OLD.id;
    END;
    CREATE TRIGGER compose_host_removed AFTER DELETE ON hosts BEGIN
      DELETE FROM local_compose_history WHERE target = OLD.id;
    END;
    ",
    // Keep existing encrypted Compose rows, scopes and host-cleanup triggers.
    "
    ALTER TABLE local_compose_history ADD COLUMN kind TEXT NOT NULL DEFAULT 'compose';
    CREATE INDEX editor_kind_sequence ON local_compose_history(kind, seq);
    ",
];

pub struct Db(Mutex<Connection>);

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self::init(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // Overwrite freed pages so removed credentials do not linger on disk.
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA secure_delete = ON;")?;
        let version: usize =
            conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
        for (index, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.execute_batch(&format!("PRAGMA user_version = {}", index + 1))?;
            tx.commit()?;
        }
        conn.execute("DELETE FROM local_metrics WHERE at < ?1", [now_ms() - crate::ops::history::RETENTION])?;
        // Quick targets are session-only. Never persist their forwarding rules.
        conn.execute_batch(
            "CREATE TEMP TABLE quick_forwards AS SELECT * FROM forwards WHERE 0;
             CREATE UNIQUE INDEX temp.quick_forward_id ON quick_forwards(id);",
        )?;
        Ok(Self(Mutex::new(conn)))
    }

    pub fn conn(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn audit(&self, kind: &str, subject: &str, detail: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO audit (at, kind, subject, detail) VALUES (?1, ?2, ?3, ?4)",
            params![now_ms(), kind, subject, detail],
        )?;
        Ok(())
    }
}

pub fn meta_get(conn: &Connection, key: &str) -> Result<Option<Vec<u8>>> {
    Ok(conn
        .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
        .optional()?)
}

pub fn meta_set(conn: &Connection, key: &str, value: &[u8]) -> Result<()> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}
