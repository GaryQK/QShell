//! Opt-in desktop transfers. A checkpoint is never a command to connect at startup.
//! Only a UUID crosses the IPC boundary on resume. Paths and SSH identity are sealed
//! in the local database; the actual file stays next to the chosen destination.
use super::{file_name, local_name, Direction, Progress, Remote, Report, Transfers, CHUNK};
use crate::{
    db::{now_ms, Db},
    error::{Error, Result},
    hosts,
    ssh::client::Peer,
    vault::Vault,
};
use ring::digest::{Context, SHA256};
use rusqlite::params;
use russh_sftp::protocol::{FileAttributes, FileType};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{ErrorKind, SeekFrom},
    path::PathBuf,
    sync::{atomic::Ordering, Arc},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

pub mod upload;

const INTERVAL: u64 = 8 * 1024 * 1024;
const SAMPLE: u64 = 64 * 1024;

#[derive(Serialize, Deserialize)]
pub struct Record {
    pub target: String,
    peer: Peer,
    source: String,
    destination: PathBuf,
    total: u64,
    modified: u32,
    local_id: (u64, u64),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    upload: bool,
    pub id: String,
    pub target: String,
    source: String,
    destination: PathBuf,
    part: PathBuf,
    done: u64,
    total: u64,
    available: bool,
}

fn context(id: &str) -> String {
    format!("download:{id}")
}

fn check_host(db: &Db, target: &str, peer: &Peer) -> Result<()> {
    let h = hosts::get(db, target)?;
    if h.address != peer.address || h.port != peer.port || h.username != peer.username {
        return Err(Error::DownloadChanged);
    }
    Ok(())
}

impl Record {
    fn part(&self, id: &str) -> PathBuf {
        self.destination
            .with_file_name(format!(".{id}.qshell-part"))
    }

    pub fn check_host(&self, db: &Db) -> Result<()> {
        check_host(db, &self.target, &self.peer)
    }

    fn check_file(&self, attrs: &FileAttributes) -> Result<()> {
        if attrs.file_type() != FileType::File
            || attrs.size != Some(self.total)
            || attrs.mtime != Some(self.modified)
        {
            return Err(Error::DownloadChanged);
        }
        Ok(())
    }

    pub fn load(db: &Db, vault: &Vault, id: &str) -> Result<Self> {
        uuid::Uuid::parse_str(id).map_err(|_| Error::Invalid("Invalid download id".into()))?;
        let sealed: Vec<u8> = db.conn().query_row(
            "SELECT sealed FROM local_downloads WHERE id=?1",
            [id],
            |r| r.get(0),
        )?;
        vault.decrypt(&context(id), &sealed)
    }

    fn vacant(&self) -> Result<()> {
        match self.destination.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
            Ok(_) => Err(Error::Exists(local_name(file_name(&self.source)))),
        }
    }
}

pub fn list(db: &Db, vault: &Vault) -> Result<Vec<Pending>> {
    let rows = {
        let conn = db.conn();
        let mut query = conn.prepare(
            "SELECT id, sealed, committed FROM local_downloads ORDER BY updated_at DESC",
        )?;
        let rows = query.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, i64>(2)?.max(0) as u64,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    rows.into_iter()
        .map(|(id, sealed, done)| {
            let record: Record = vault.decrypt(&context(&id), &sealed)?;
            let available = record.check_host(db).is_ok();
            Ok(Pending {
                upload: false,
                part: record.part(&id),
                id,
                target: record.target,
                source: record.source,
                destination: record.destination,
                total: record.total,
                done,
                available,
            })
        })
        .collect()
}

// Never append to a replacement file, even when it has the same length and name.
#[cfg(windows)]
fn identity(file: &fs::File) -> Result<(u64, u64)> {
    let info = winapi_util::file::information(file)?;
    if info.number_of_links() != 1 {
        return Err(Error::DownloadChanged);
    }
    Ok((info.volume_serial_number(), info.file_index()))
}

#[cfg(unix)]
fn identity(file: &fs::File) -> Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    if meta.nlink() != 1 {
        return Err(Error::DownloadChanged);
    }
    Ok((meta.dev(), meta.ino()))
}

fn locked_file(path: &std::path::Path, create: bool) -> Result<fs::File> {
    if !create && !path.symlink_metadata()?.is_file() {
        return Err(Error::DownloadChanged);
    }
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create_new(create);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    file.try_lock().map_err(|_| Error::DownloadBusy)?;
    if !file.metadata()?.is_file() {
        return Err(Error::DownloadChanged);
    }
    Ok(file)
}

/// Forgetting a record never deletes user files. Deleting the UUID part is a
/// separate user choice and never touches an existing final destination.
pub fn discard(db: &Db, vault: &Vault, id: &str, remove_part: bool) -> Result<()> {
    let record = Record::load(db, vault, id)?;
    let path = record.part(id);
    let _lock = match locked_file(&path, false) {
        Ok(file) => Some(file),
        Err(Error::DownloadBusy) => return Err(Error::DownloadBusy),
        Err(Error::Io(e)) if e.kind() == ErrorKind::NotFound => None,
        Err(_) if !remove_part => None,
        Err(e) => return Err(e),
    };
    if remove_part {
        if let Some(file) = &_lock {
            if identity(file)? != record.local_id {
                return Err(Error::DownloadChanged);
            }
            fs::remove_file(path)?;
        }
    }
    db.conn()
        .execute("DELETE FROM local_downloads WHERE id=?1", [id])?;
    Ok(())
}

pub struct Job {
    pub id: String,
    record: Record,
    db: Arc<Db>,
    file: tokio::fs::File,
}

impl Job {
    pub async fn create(
        db: Arc<Db>,
        vault: &Vault,
        remote: &Remote,
        target: String,
        source: String,
        dir: PathBuf,
    ) -> Result<Self> {
        super::super::check_target(&source)?;
        if !dir.is_absolute() || target.starts_with("quick:") {
            return Err(Error::DownloadChanged);
        }
        let attrs = remote.sftp.symlink_metadata(source.as_str()).await?;
        let mut record = Record {
            local_id: (0, 0),
            target,
            peer: remote.connection.peer.clone(),
            destination: dir.join(local_name(file_name(&source))),
            source,
            total: attrs.size.ok_or(Error::DownloadChanged)?,
            modified: attrs.mtime.ok_or(Error::DownloadChanged)?,
        };
        record.check_host(&db)?;
        record.check_file(&attrs)?;
        record.vacant()?;
        let id = uuid::Uuid::new_v4().to_string();
        let path = record.part(&id);
        let file = locked_file(&path, true)?;
        let inserted = (|| -> Result<()> {
            // Publication needs a no-replace hard link. Test this on the selected
            // volume before downloading gigabytes onto an unsupported drive.
            let probe = path.with_extension("qshell-probe");
            fs::hard_link(&path, &probe).map_err(|_| Error::DownloadFilesystem)?;
            fs::remove_file(probe)?;
            record.local_id = identity(&file)?;
            let sealed = vault.encrypt(&context(&id), &record)?;
            db.conn().execute(
                "INSERT INTO local_downloads(id,sealed,updated_at) VALUES(?1,?2,?3)",
                params![id, sealed, now_ms()],
            )?;
            Ok(())
        })();
        if let Err(e) = inserted {
            drop(file);
            let _ = fs::remove_file(path);
            return Err(e);
        }
        Ok(Self {
            id,
            record,
            db,
            file: tokio::fs::File::from_std(file),
        })
    }

    pub fn reopen(db: Arc<Db>, id: String, record: Record, remote: &Remote) -> Result<Self> {
        record.check_host(&db)?;
        if record.peer != remote.connection.peer {
            return Err(Error::DownloadChanged);
        }
        record.vacant()?;
        let file = locked_file(&record.part(&id), false)?;
        if identity(&file)? != record.local_id {
            return Err(Error::DownloadChanged);
        }
        Ok(Self {
            id,
            record,
            db,
            file: tokio::fs::File::from_std(file),
        })
    }

    pub fn spawn(self, transfers: &Arc<Transfers>, remote: Arc<Remote>, report: Report) -> String {
        let name = local_name(file_name(&self.record.source));
        transfers.enqueue(
            Some(self.id.clone()),
            name,
            Direction::Download,
            report,
            move |p| async move { self.run(&remote, &p).await },
        )
    }

    async fn save(&mut self, bytes: u64, hash: &Context) -> Result<()> {
        self.file.flush().await?;
        self.file.sync_data().await?;
        let digest = hash.clone().finish();
        let count = self.db.conn().execute(
            "UPDATE local_downloads SET committed=?2,digest=?3,updated_at=?4 WHERE id=?1",
            params![
                self.id,
                i64::try_from(bytes).map_err(|_| Error::DownloadChanged)?,
                digest.as_ref(),
                now_ms()
            ],
        )?;
        if count != 1 {
            return Err(Error::DownloadChanged);
        }
        Ok(())
    }

    pub async fn run(mut self, remote: &Remote, p: &Progress) -> Result<()> {
        let total = self.record.total;
        p.total.store(total, Ordering::Relaxed);
        let (committed, digest): (i64, Option<Vec<u8>>) = self.db.conn().query_row(
            "SELECT committed,digest FROM local_downloads WHERE id=?1",
            [&self.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let committed = u64::try_from(committed).map_err(|_| Error::DownloadChanged)?;
        let len = self.file.metadata().await?.len();
        if len < committed || len > total || len - committed > INTERVAL + CHUNK as u64 {
            return Err(Error::DownloadChanged);
        }
        let mut reader = remote.sftp.open(self.record.source.as_str()).await?;
        self.record.check_file(&reader.metadata().await?)?;
        let mut hash = Context::new(&SHA256);
        let mut buf = vec![0; CHUNK];
        let mut offset = 0;
        // Rehash the committed prefix locally. Only reread the tail straddling the
        // most recent durable checkpoint over SFTP, never the whole prefix.
        while offset < committed {
            p.ready().await?;
            let n = (committed - offset).min(CHUNK as u64) as usize;
            self.file.read_exact(&mut buf[..n]).await?;
            hash.update(&buf[..n]);
            offset += n as u64;
            p.checking.store(offset, Ordering::Relaxed);
        }
        if committed > 0 && digest.as_deref() != Some(hash.clone().finish().as_ref()) {
            return Err(Error::DownloadChanged);
        }
        let start = committed.saturating_sub(SAMPLE);
        if len > 0 {
            self.file.seek(SeekFrom::Start(start)).await?;
            reader.seek(SeekFrom::Start(start)).await?;
            super::verify_prefix(&mut self.file, &mut reader, len - start, p)
                .await
                .map_err(|e| match e {
                    Error::Conflict => Error::DownloadChanged,
                    other => other,
                })?;
            self.file.seek(SeekFrom::Start(committed)).await?;
            while offset < len {
                let n = (len - offset).min(CHUNK as u64) as usize;
                self.file.read_exact(&mut buf[..n]).await?;
                hash.update(&buf[..n]);
                offset += n as u64;
            }
        }
        p.done.store(len, Ordering::Relaxed);
        p.checking.store(0, Ordering::Relaxed);
        let mut saved = committed;
        while offset < total {
            if offset - saved >= INTERVAL
                || ((*p.paused.borrow() || p.cancel.is_cancelled()) && offset != saved)
            {
                self.save(offset, &hash).await?;
                saved = offset;
            }
            p.ready().await?;
            let n = (total - offset).min(CHUNK as u64) as usize;
            let count = reader.read(&mut buf[..n]).await?;
            if count == 0 {
                return Err(Error::DownloadChanged);
            }
            p.pace(count).await?;
            self.file.write_all(&buf[..count]).await?;
            hash.update(&buf[..count]);
            offset += count as u64;
            p.advance(count);
        }
        self.save(total, &hash).await?;
        p.ready().await?;
        self.record.check_file(&reader.metadata().await?)?;
        self.record.check_file(
            &remote
                .sftp
                .symlink_metadata(self.record.source.as_str())
                .await?,
        )?;
        let part = self.record.part(&self.id);
        if self.file.metadata().await?.len() != total
            || !part.symlink_metadata()?.is_file()
            || identity(&fs::File::open(&part)?)? != self.record.local_id
        {
            return Err(Error::DownloadChanged);
        }
        // Atomic, no-clobber publication. An unsupported filesystem retains the part.
        self.record.vacant()?;
        tokio::fs::hard_link(&part, &self.record.destination).await?;
        tokio::fs::remove_file(&part).await?;
        self.db
            .conn()
            .execute("DELETE FROM local_downloads WHERE id=?1", [&self.id])?;
        Ok(())
    }
}
