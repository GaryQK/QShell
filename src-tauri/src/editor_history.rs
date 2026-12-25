//! Only pre-write snapshots from saved hosts belong here. Never place file contents in
//! audit entries, sync payloads, a remote backup directory or a plaintext column.
use crate::compose::Document;
use ring::digest::{digest, SHA256};

use crate::{
    db::{now_ms, Db},
    error::{Error, Result},
    ssh::client::Peer,
    vault::Vault,
};
use rusqlite::params;
use serde::Serialize;

pub(crate) fn hash(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(64);
    for byte in digest(&SHA256, bytes).as_ref() {
        write!(out, "{byte:02x}").unwrap();
    }
    out
}

#[derive(Serialize)]
pub struct Version {
    at: i64,
    text: String,
}

pub struct Archive<'a> {
    db: &'a Db,
    vault: &'a Vault,
    target: &'a str,
    scope: String,
    kind: &'static str,
}

impl<'a> Archive<'a> {
    pub fn new(
        db: &'a Db,
        vault: &'a Vault,
        target: &'a str,
        peer: &Peer,
        doc: &Document,
    ) -> Result<Self> {
        if target.starts_with("quick:") {
            return Err(Error::Denied);
        }
        let scope = hash(&serde_json::to_vec(&(target, peer, doc))?);
        Ok(Self {
            db,
            vault,
            target,
            scope,
            kind: "compose",
        })
    }

    /// The identity is computed on the backend from the SSH peer and both
    /// the requested and canonical SFTP paths, never supplied by the UI.
    pub fn sftp(db: &'a Db, vault: &'a Vault, target: &'a str, identity: &str) -> Result<Self> {
        if target.starts_with("quick:") {
            return Err(Error::Denied);
        }
        let scope = hash(&serde_json::to_vec(&("sftp", target, identity))?);
        Ok(Self {
            db,
            vault,
            target,
            scope,
            kind: "sftp",
        })
    }

    fn context(&self, id: &str, at: i64) -> String {
        format!("{}:{}:{id}:{at}", self.kind, self.scope)
    }

    pub fn capture(&self, text: &str) -> Result<()> {
        let id = uuid::Uuid::new_v4().to_string();
        let at = now_ms();
        let sealed = self.vault.encrypt(&self.context(&id, at), &text)?;
        let mut conn = self.db.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO local_compose_history(target,scope,at,id,sealed,kind) VALUES(?1,?2,?3,?4,?5,?6)",
            params![self.target, self.scope, at, id, sealed, self.kind],
        )?;
        // Bound space per document and across documents. Sequence order is
        // stable even when two captures share a timestamp or the clock moves.
        tx.execute("DELETE FROM local_compose_history WHERE seq IN
            (SELECT seq FROM local_compose_history WHERE scope=?1 ORDER BY seq DESC LIMIT -1 OFFSET 10)", [&self.scope])?;
        tx.execute(
            "DELETE FROM local_compose_history WHERE seq IN
            (SELECT seq FROM local_compose_history WHERE kind=?1 ORDER BY seq DESC LIMIT -1 OFFSET ?2)",
            params![self.kind, if self.kind == "sftp" { 50 } else { 200 }],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn versions(&self, clear: bool) -> Result<Vec<Version>> {
        if !self.vault.is_unlocked() {
            return Err(Error::VaultLocked);
        }
        if clear {
            self.db.conn().execute(
                "DELETE FROM local_compose_history WHERE scope=?1",
                [&self.scope],
            )?;
            return Ok(vec![]);
        }
        let records = {
            let conn = self.db.conn();
            let mut stmt = conn.prepare("SELECT id,at,sealed FROM local_compose_history WHERE scope=?1 ORDER BY seq DESC LIMIT 10")?;
            let rows = stmt.query_map([&self.scope], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        records
            .into_iter()
            .map(|(id, at, bytes)| {
                let text = self.vault.decrypt(&self.context(&id, at), &bytes)?;
                Ok(Version { at, text })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::open_vault;

    fn fixture() -> (Peer, Document) {
        let peer = Peer {
            address: "nas".into(),
            port: 22,
            username: "me".into(),
            fingerprint: "one".into(),
        };
        let doc = Document {
            name: "demo".into(),
            directory: "/app".into(),
            path: "/app/main.yml".into(),
            files: vec!["/app/main.yml".into()],
        };
        (peer, doc)
    }

    #[test]
    fn archive_is_sealed_bounded_and_bound_to_host_peer_and_override_order() {
        let db = Db::in_memory();
        let vault = open_vault(&db);
        let (mut peer, mut doc) = fixture();
        let archive = Archive::new(&db, &vault, "host", &peer, &doc).unwrap();
        for n in 0..12 {
            archive.capture(&format!("private_value_{n}")).unwrap();
        }
        let versions = archive.versions(false).unwrap();
        assert_eq!(versions.len(), 10);
        assert_eq!(versions[0].text, "private_value_11");
        assert_eq!(versions[9].text, "private_value_2");
        let blob: Vec<u8> = db
            .conn()
            .query_row(
                "SELECT sealed FROM local_compose_history LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!String::from_utf8_lossy(&blob).contains("private_value"));
        assert!(Archive::new(&db, &vault, "quick:demo", &peer, &doc).is_err());
        assert!(Archive::new(&db, &vault, "other", &peer, &doc)
            .unwrap()
            .versions(false)
            .unwrap()
            .is_empty());
        doc.files.push("/app/override.yml".into());
        assert!(Archive::new(&db, &vault, "host", &peer, &doc)
            .unwrap()
            .versions(false)
            .unwrap()
            .is_empty());
        doc.files.pop();
        peer.fingerprint = "other".into();
        let other = Archive::new(&db, &vault, "host", &peer, &doc).unwrap();
        assert!(other.versions(false).unwrap().is_empty());
        other.capture("keep").unwrap();
        archive.versions(true).unwrap();
        assert!(archive.versions(false).unwrap().is_empty());
        assert_eq!(other.versions(false).unwrap()[0].text, "keep");
    }

    #[test]
    fn device_limit_and_host_cleanup_are_independent_of_document_scope() {
        let db = Db::in_memory();
        let vault = open_vault(&db);
        let (peer, mut doc) = fixture();
        db.conn()
            .execute(
                "INSERT INTO hosts(id,name,address,port,username,auth,created_at,updated_at)
            VALUES('host','NAS','nas',22,'me','password',0,0)",
                [],
            )
            .unwrap();
        let first = Archive::new(&db, &vault, "host", &peer, &doc).unwrap();
        first.capture("old").unwrap();
        for i in 0..200 {
            doc.name = format!("project-{i}");
            Archive::new(&db, &vault, "host", &peer, &doc)
                .unwrap()
                .capture("config")
                .unwrap();
        }
        let count = || {
            db.conn()
                .query_row("SELECT COUNT(*) FROM local_compose_history", [], |r| {
                    r.get::<_, i64>(0)
                })
                .unwrap()
        };
        assert_eq!(count(), 200);
        assert!(first.versions(false).unwrap().is_empty());
        db.conn()
            .execute("UPDATE hosts SET name='new name'", [])
            .unwrap();
        assert_eq!(count(), 200);
        db.conn().execute("UPDATE hosts SET port=2222", []).unwrap();
        assert_eq!(count(), 0);
        first.capture("again").unwrap();
        db.conn()
            .execute("DELETE FROM hosts WHERE id='host'", [])
            .unwrap();
        assert_eq!(count(), 0);
    }

    #[test]
    fn sftp_retention_is_isolated_from_compose_and_quick_hosts() {
        let db = Db::in_memory();
        let vault = open_vault(&db);
        let (peer, doc) = fixture();
        let compose = Archive::new(&db, &vault, "host", &peer, &doc).unwrap();
        compose.capture("original").unwrap();
        let file = |path: &str| Archive::sftp(&db, &vault, "host", path).unwrap();
        assert!(Archive::sftp(&db, &vault, "quick:test", "file").is_err());
        for i in 0..51 {
            file(&i.to_string()).capture("private").unwrap();
        }
        assert!(file("0").versions(false).unwrap().is_empty());
        assert_eq!(file("50").versions(false).unwrap()[0].text, "private");
        file("50").versions(true).unwrap();
        assert!(file("50").versions(false).unwrap().is_empty());
        assert_eq!(compose.versions(false).unwrap()[0].text, "original");
    }

    #[test]
    fn archived_content_cannot_be_swapped_or_read_while_locked() {
        let db = Db::in_memory();
        let vault = open_vault(&db);
        let (peer, doc) = fixture();
        let archive = Archive::new(&db, &vault, "host", &peer, &doc).unwrap();
        archive.capture("v1").unwrap();
        db.conn()
            .execute("UPDATE local_compose_history SET id='changed'", [])
            .unwrap();
        assert!(archive.versions(false).is_err());
        vault.set_password(&db, None, "test-password").unwrap();
        vault.lock(&db).unwrap();
        assert!(matches!(archive.versions(true), Err(Error::VaultLocked)));
        assert!(matches!(archive.capture("v2"), Err(Error::VaultLocked)));
    }
}
