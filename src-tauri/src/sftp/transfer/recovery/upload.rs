//! A resumable upload never reopens the final path for writing. Only the sealed
//! record can select a remote staging path. No shell path translation on a NAS.
use super::super::{verify_prefix_with, Direction, Progress, Report, Transfers};
use super::{check_host, identity, Pending, CHUNK, INTERVAL};
use crate::{
    db::{now_ms, Db},
    error::{Error, Result},
    sftp::{check_name, check_target, join, Remote},
    ssh::client::Peer,
    vault::Vault,
};
use ring::digest::{Context, SHA256};
use rusqlite::params;
use russh_sftp::protocol::{FileAttributes, FileType, OpenFlags};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    sync::{atomic::Ordering, Arc},
    time::SystemTime,
};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

#[derive(Serialize, Deserialize)]
pub struct Record {
    pub target: String,
    peer: Peer,
    source: PathBuf,
    directory: String,
    name: String,
    total: u64,
    modified: SystemTime,
    local_id: (u64, u64),
    digest: Vec<u8>,
}

fn context(id: &str) -> String {
    format!("upload:{id}")
}

impl Record {
    pub fn load(db: &Db, vault: &Vault, id: &str) -> Result<Self> {
        uuid::Uuid::parse_str(id).map_err(|_| Error::Invalid("Invalid upload id".into()))?;
        let sealed: Vec<u8> =
            db.conn()
                .query_row("SELECT sealed FROM local_uploads WHERE id=?1", [id], |r| {
                    r.get(0)
                })?;
        vault.decrypt(&context(id), &sealed)
    }
    pub fn check_host(&self, db: &Db) -> Result<()> {
        check_host(db, &self.target, &self.peer).map_err(|_| Error::UploadChanged)
    }
    fn destination(&self) -> String {
        join(&self.directory, &self.name)
    }
    fn part(&self, id: &str) -> String {
        join(&self.directory, &format!(".{id}.qshell-part"))
    }
    fn check_source(&self, meta: &fs::Metadata) -> Result<()> {
        if !meta.is_file() || meta.len() != self.total || meta.modified()? != self.modified {
            return Err(Error::UploadChanged);
        }
        Ok(())
    }
}

pub fn list(db: &Db, vault: &Vault) -> Result<Vec<Pending>> {
    let rows = {
        let conn = db.conn();
        let mut stmt =
            conn.prepare("SELECT id,sealed,committed FROM local_uploads ORDER BY updated_at DESC")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    rows.into_iter()
        .map(|(id, sealed, done)| {
            let job: Record = vault.decrypt(&context(&id), &sealed)?;
            Ok(Pending {
                upload: true,
                part: job.part(&id).into(),
                destination: job.destination().into(),
                available: job.check_host(db).is_ok(),
                source: job.source.to_string_lossy().into_owned(),
                total: job.total,
                done: done.max(0) as u64,
                id,
                target: job.target,
            })
        })
        .collect()
}

/// Forgetting is deliberately local. It cannot delete an unrelated remote file
/// if the user has since changed their NAS or replaced the partial file.
pub fn forget(db: &Db, vault: &Vault, transfers: &Transfers, id: &str) -> Result<()> {
    let _ = Record::load(db, vault, id)?;
    let running = transfers.running.lock().unwrap_or_else(|e| e.into_inner());
    if running.contains_key(id) {
        return Err(Error::DownloadBusy);
    }
    db.conn()
        .execute("DELETE FROM local_uploads WHERE id=?1", [id])?;
    Ok(())
}

fn open_source(source: &std::path::Path) -> Result<(tokio::fs::File, (u64, u64))> {
    if !source.is_absolute() || !source.symlink_metadata()?.is_file() {
        return Err(Error::UploadChanged);
    }
    let file = fs::File::open(source)?;
    file.try_lock().map_err(|_| Error::DownloadBusy)?;
    let id = identity(&file).map_err(|_| Error::UploadChanged)?;
    Ok((tokio::fs::File::from_std(file), id))
}

async fn fingerprint(file: &mut tokio::fs::File, progress: Option<&Progress>) -> Result<Vec<u8>> {
    let mut hash = Context::new(&SHA256);
    let mut buf = vec![0; CHUNK];
    loop {
        if let Some(p) = progress {
            p.ready().await?;
        }
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        if let Some(p) = progress {
            p.checking.fetch_add(n as u64, Ordering::Relaxed);
        }
    }
    file.rewind().await?;
    Ok(hash.finish().as_ref().to_vec())
}

fn check_part(attrs: &FileAttributes, len: u64) -> Result<()> {
    if attrs.file_type() != FileType::File
        || attrs.size != Some(len)
        || attrs.permissions.is_none_or(|m| m & 0o077 != 0)
    {
        return Err(Error::UploadChanged);
    }
    Ok(())
}

pub struct Job {
    pub id: String,
    db: Arc<Db>,
    record: Record,
    file: tokio::fs::File,
    fresh: bool,
}

impl Job {
    pub async fn create(
        db: Arc<Db>,
        vault: &Vault,
        remote: &Remote,
        target: String,
        source: PathBuf,
        directory: String,
    ) -> Result<Self> {
        if target.starts_with("quick:")
            || !directory.starts_with('/')
            || directory.split('/').any(|s| s == "..")
        {
            return Err(Error::UploadChanged);
        }
        check_host(&db, &target, &remote.connection.peer).map_err(|_| Error::UploadChanged)?;
        let name = source
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or(Error::UploadChanged)?
            .to_owned();
        check_name(&name)?;
        let dir = remote.sftp.canonicalize(directory).await?;
        let directory = dir.to_str().map_err(|_| Error::UploadChanged)?.to_owned();
        let destination = join(&directory, &name);
        check_target(&destination)?;
        remote.vacant(&destination).await?;
        let (mut file, local_id) = open_source(&source)?;
        let meta = file.metadata().await?;
        let record = Record {
            target,
            peer: remote.connection.peer.clone(),
            source,
            directory,
            name,
            total: meta.len(),
            modified: meta.modified()?,
            local_id,
            digest: fingerprint(&mut file, None).await?,
        };
        record.check_source(&file.metadata().await?)?;
        record.check_host(&db)?;
        let id = uuid::Uuid::new_v4().to_string();
        let sealed = vault.encrypt(&context(&id), &record)?;
        db.conn().execute(
            "INSERT INTO local_uploads(id,sealed,updated_at) VALUES(?1,?2,?3)",
            params![id, sealed, now_ms()],
        )?;
        Ok(Self {
            id,
            db,
            record,
            file,
            fresh: true,
        })
    }

    pub fn reopen(db: Arc<Db>, id: String, record: Record, remote: &Remote) -> Result<Self> {
        record.check_host(&db)?;
        if record.peer != remote.connection.peer {
            return Err(Error::UploadChanged);
        }
        let (file, local_id) = open_source(&record.source)?;
        if local_id != record.local_id {
            return Err(Error::UploadChanged);
        }
        Ok(Self {
            id,
            db,
            record,
            file,
            fresh: false,
        })
    }

    pub fn spawn(self, transfers: &Arc<Transfers>, remote: Arc<Remote>, report: Report) -> String {
        transfers.enqueue(
            Some(self.id.clone()),
            self.record.name.clone(),
            Direction::Upload,
            report,
            move |p| async move { self.run(&remote, &p).await },
        )
    }

    fn save(&self, done: u64) -> Result<()> {
        let count = self.db.conn().execute(
            "UPDATE local_uploads SET committed=?2,updated_at=?3 WHERE id=?1",
            params![
                self.id,
                i64::try_from(done).map_err(|_| Error::UploadChanged)?,
                now_ms()
            ],
        )?;
        if count != 1 {
            return Err(Error::UploadChanged);
        }
        Ok(())
    }

    async fn run(mut self, remote: &Remote, p: &Progress) -> Result<()> {
        let r = &self.record;
        let part = r.part(&self.id);
        let destination = r.destination();
        let committed: i64 = self.db.conn().query_row(
            "SELECT committed FROM local_uploads WHERE id=?1",
            [&self.id],
            |r| r.get(0),
        )?;
        let committed = u64::try_from(committed).map_err(|_| Error::UploadChanged)?;
        p.total.store(r.total, Ordering::Relaxed);
        p.ready().await?;
        r.check_host(&self.db)?;
        r.check_source(&self.file.metadata().await?)?;
        if !self.fresh && fingerprint(&mut self.file, Some(p)).await? != r.digest {
            return Err(Error::UploadChanged);
        }
        let canonical = remote.sftp.canonicalize(r.directory.as_str()).await?;
        if canonical.to_str().ok() != Some(r.directory.as_str()) {
            return Err(Error::UploadChanged);
        }
        remote.vacant(&destination).await?;
        let attrs = remote
            .sftp
            .symlink_metadata(part.as_str())
            .await
            .map_err(Error::from);
        let rw = OpenFlags::READ | OpenFlags::WRITE;
        let (mut writer, offset) = match attrs {
            Err(Error::NotFound(_)) if committed == 0 => {
                let flags = rw | OpenFlags::CREATE | OpenFlags::EXCLUDE;
                let attrs = FileAttributes {
                    permissions: Some(0o600),
                    ..FileAttributes::empty()
                };
                (
                    remote
                        .sftp
                        .open_with_flags_and_attributes(part.as_str(), flags, attrs)
                        .await?,
                    0,
                )
            }
            Ok(meta) if !self.fresh => {
                let len = meta.size.ok_or(Error::UploadChanged)?;
                if len < committed || len > r.total || len - committed > INTERVAL + CHUNK as u64 {
                    return Err(Error::UploadChanged);
                }
                check_part(&meta, len)?;
                (remote.sftp.open_with_flags(part.as_str(), rw).await?, len)
            }
            Err(e) => return Err(e),
            _ => return Err(Error::UploadChanged),
        };
        check_part(&writer.metadata().await?, offset)?;
        // Read and append through the same handle. Acknowledged packet writes may
        // have landed out of order, so size alone is not evidence of a valid prefix.
        let mut sent = Context::new(&SHA256);
        verify_prefix_with(&mut self.file, &mut writer, offset, p, |bytes| {
            sent.update(bytes);
            p.checking.fetch_add(bytes.len() as u64, Ordering::Relaxed);
        })
        .await
        .map_err(|e| match e {
            Error::Conflict => Error::UploadChanged,
            other => other,
        })?;
        check_part(&writer.metadata().await?, offset)?;
        writer.seek(std::io::SeekFrom::Start(offset)).await?;
        p.done.store(offset, Ordering::Relaxed);
        p.checking.store(0, Ordering::Relaxed);
        let mut saved = committed;
        let mut buf = vec![0; CHUNK];
        while p.done() < r.total {
            if p.done() - saved >= INTERVAL
                || (p.done() != saved && (*p.paused.borrow() || p.cancel.is_cancelled()))
            {
                writer.flush().await?;
                self.save(p.done())?;
                saved = p.done();
            }
            p.ready().await?;
            let len = (r.total - p.done()).min(CHUNK as u64) as usize;
            self.file.read_exact(&mut buf[..len]).await?;
            sent.update(&buf[..len]);
            p.pace(len).await?;
            writer.write_all(&buf[..len]).await?;
            p.advance(len);
        }
        writer.flush().await?;
        writer.shutdown().await?;
        // Account for concurrent local edits even on advisory-lock filesystems.
        if sent.finish().as_ref() != r.digest {
            return Err(Error::UploadChanged);
        }
        self.save(p.done())?;
        p.ready().await?;
        r.check_source(&self.file.metadata().await?)?;
        r.check_host(&self.db)?;
        check_part(&remote.sftp.symlink_metadata(part.as_str()).await?, r.total)?;
        remote.vacant(&destination).await?;
        // Standard SFTP rename, never posix-rename (which replaces a destination).
        remote.sftp.rename(part.as_str(), destination).await?;
        self.db
            .conn()
            .execute("DELETE FROM local_uploads WHERE id=?1", [&self.id])?;
        Ok(())
    }
}
