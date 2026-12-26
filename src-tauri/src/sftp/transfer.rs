//! Upload and download queue.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use futures_util::{stream, StreamExt};
use russh::ChannelMsg;
use russh_sftp::protocol::FileType;
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt},
    sync::Semaphore,
};
use tokio_util::sync::CancellationToken;

use super::{file_name, join, part_name, Remote};
use crate::error::{Error, Result};

pub mod recovery;

mod policy;
pub use policy::Policy;
const CHUNK: usize = 256 * 1024;
const REPORT_EVERY: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    Upload,
    Download,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OnConflict {
    /// Fail with `Exists` so the UI can ask.
    Ask,
    Overwrite,
    /// Pick a free name such as `file (1).txt`.
    Rename,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum State {
    Queued,
    Running,
    Paused,
    Done,
    Cancelled,
    Failed { error: Error },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    pub id: String,
    pub name: String,
    pub direction: Direction,
    pub recoverable: bool,
    pub checking: u64,
    pub resumes: u64,
    pub done: u64,
    /// Zero while the size is still unknown.
    pub total: u64,
    #[serde(flatten)]
    pub state: State,
}

pub type Report = Arc<dyn Fn(Update) + Send + Sync>;

pub struct Transfers {
    gate: Mutex<(Policy, Arc<Semaphore>)>,
    running: Mutex<HashMap<String, Arc<Progress>>>,
}

impl Default for Transfers {
    fn default() -> Self {
        Self::with_policy(Policy::default())
    }
}

/// Shared by a transfer and the timer that reports on it.
pub struct Progress {
    policy: Policy,
    deadline: Mutex<tokio::time::Instant>,
    done: AtomicU64,
    // Bytes scanned during recovery; these are not new transfer bytes.
    checking: AtomicU64,
    resumes: AtomicU64,
    total: AtomicU64,
    cancel: CancellationToken,
    paused: tokio::sync::watch::Sender<bool>,
}

impl Progress {
    pub fn new(cancel: CancellationToken) -> Self {
        Self {
            policy: Policy::default(),
            deadline: Mutex::new(tokio::time::Instant::now()),
            checking: AtomicU64::new(0),
            resumes: AtomicU64::new(0),
            done: AtomicU64::new(0),
            total: AtomicU64::new(0),
            cancel,
            paused: tokio::sync::watch::channel(false).0,
        }
    }

    async fn ready(&self) -> Result<()> {
        if self.cancel.is_cancelled() { return Err(Error::Cancelled); }
        if *self.paused.borrow() {
            let mut paused = self.paused.subscribe();
            tokio::select! {
                _ = paused.wait_for(|p| !p) => (),
                () = self.cancel.cancelled() => return Err(Error::Cancelled),
            }
        }
        Ok(())
    }

    fn advance(&self, bytes: usize) {
        self.done.fetch_add(bytes as u64, Ordering::Relaxed);
    }

    pub fn done(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }
}

impl Transfers {
    #[cfg(desktop)]
    pub fn is_active(&self) -> bool {
        !self.running.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
    }

    #[cfg(test)]
    pub(crate) fn bytes_copied(&self, id: &str) -> Option<u64> {
        self.running.lock().unwrap().get(id).map(|job| job.done())
    }

    pub fn cancel(&self, id: &str) {
        if let Some(job) = self.running.lock().unwrap_or_else(|e| e.into_inner()).get(id) {
            job.cancel.cancel();
        }
    }

    pub fn pause(&self, id: &str, paused: bool) {
        if let Some(job) = self.running.lock().unwrap_or_else(|e| e.into_inner()).get(id) {
            job.paused.send_replace(paused);
        }
    }

    pub fn spawn(
        self: &Arc<Self>,
        remote: Arc<Remote>,
        direction: Direction,
        source: String,
        target_dir: String,
        on_conflict: OnConflict,
        report: Report,
    ) -> String {
        let name = match direction {
            Direction::Download => file_name(&source).to_owned(),
            Direction::Upload => Path::new(&source)
                .file_name()
                .map_or_else(|| source.clone(), |n| n.to_string_lossy().into_owned()),
        };
        self.enqueue(None, name, direction, report, move |progress| async move {
            match direction {
                Direction::Upload => {
                    upload(&remote, Path::new(&source), &target_dir, on_conflict, &progress, false).await
                }
                Direction::Download => {
                    download(&remote, &source, Path::new(&target_dir), on_conflict, &progress, false).await
                }
            }
        })
    }

    /// An accepted job owns its local path, but retries require a fresh grant
    /// check. Never merge folders or assume that SFTP and shell roots match.
    #[cfg(desktop)]
    pub fn spawn_pane(
        self: &Arc<Self>, remote: Arc<Remote>, direction: Direction,
        local: (PathBuf, String), remote_path: String, conflict: OnConflict, report: Report,
    ) -> String {
        let (root, relative) = local;
        let name = file_name(if direction == Direction::Upload { &relative } else { &remote_path }).to_owned();
        self.enqueue(None, name, direction, report, move |progress| async move {
            if conflict == OnConflict::Overwrite { return Err(Error::Denied); }
            let path = tokio::task::spawn_blocking(move || crate::local::resolve(&root, &relative))
                .await.map_err(|e| Error::Invalid(e.to_string()))??;
            match direction {
                Direction::Upload => upload(&remote, &path, &remote_path, conflict, &progress, true).await,
                Direction::Download => download(&remote, &remote_path, &path, conflict, &progress, true).await,
            }
        })
    }

    fn enqueue<F>(
        self: &Arc<Self>,
        saved_id: Option<String>,
        name: String,
        direction: Direction,
        report: Report,
        run: impl FnOnce(Arc<Progress>) -> F + Send + 'static,
    ) -> String
    where
        F: std::future::Future<Output = Result<()>> + Send + 'static,
    {
        let recoverable = saved_id.is_some();
        let id = saved_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let cancel = CancellationToken::new();
        let (slots, progress) = {
            let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
            let (policy, slots) = self.gate.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let progress = Arc::new(Progress { policy, ..Progress::new(cancel.clone()) });
            running.insert(id.clone(), progress.clone());
            (slots, progress)
        };
        let send = {
            let (id, progress) = (id.clone(), progress.clone());
            move |state: State| {
                report(Update {
                    id: id.clone(),
                    name: name.clone(),
                    direction,
                    recoverable,
                    checking: progress.checking.load(Ordering::Relaxed),
                    resumes: progress.resumes.load(Ordering::Relaxed),
                    done: progress.done(),
                    total: progress.total.load(Ordering::Relaxed),
                    state,
                });
            }
        };
        send(State::Queued);

        let this = self.clone();
        let key = id.clone();
        tokio::spawn(async move {
            let work = async {
                let _slot = tokio::select! {
                    biased;
                    () = cancel.cancelled() => return Err(Error::Cancelled),
                    permit = slots.acquire() => permit.map_err(|_| Error::Cancelled)?,
                };
                *progress.deadline.lock().unwrap_or_else(|e| e.into_inner()) = tokio::time::Instant::now();
                send(State::Running);
                let job = run(progress.clone());
                tokio::pin!(job);
                let mut timer = tokio::time::interval(REPORT_EVERY);
                loop {
                    tokio::select! {
                        result = &mut job => return result,
                        _ = timer.tick() => send(if *progress.paused.borrow() { State::Paused } else { State::Running }),
                    }
                }
            };
            // A transfer cancels itself between chunks, so that it can clean up.
            // Only the wait in the queue is interrupted from outside.
            let result = tokio::select! {
                result = work => result,
                () = async {
                    cancel.cancelled().await;
                    tokio::time::sleep(Duration::from_secs(10)).await;
                } => Err(Error::Cancelled),
            };
            this.running
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&key);
            send(match result {
                Ok(()) => State::Done,
                Err(_) if cancel.is_cancelled() => State::Cancelled,
                Err(error) => State::Failed { error },
            });
        });
        id
    }
}

// russh-sftp wraps protocol failures in io::Error. Do not retry local IO
// failures, access denials, arbitrary server messages or final publication.
fn copy_error(error: std::io::Error) -> Error {
    match error.get_ref().and_then(|e| e.downcast_ref::<super::SftpError>()) {
        Some(e) => Error::from(e.clone()),
        None => Error::Io(error),
    }
}

/// Small files spend nearly all their time waiting for replies, so the files of
/// a folder are copied side by side.
const FILES_AT_ONCE: usize = 32;

/// What the files of one job share.
struct Group {
    /// Ends all files after the first error, and with the job.
    stop: CancellationToken,
    /// Replaces a file channel that broke. One for all, because servers limit
    /// the channels per login.
    spare: tokio::sync::Mutex<Option<Arc<Remote>>>,
}

impl Group {
    fn new(job: &Progress) -> Self {
        Self { stop: job.cancel.child_token(), spare: Default::default() }
    }

    /// A working channel to continue with after `failed` broke.
    async fn replace(
        &self,
        job: &Progress,
        remote: &Remote,
        failed: Option<&Arc<Remote>>,
    ) -> Result<Arc<Remote>> {
        let mut spare = self.spare.lock().await;
        if let Some(current) = spare.as_ref() {
            if failed.is_none_or(|f| !Arc::ptr_eq(f, current)) {
                return Ok(current.clone());
            }
        }
        job.resumes.fetch_add(1, Ordering::Relaxed);
        let channel = remote.connection.open_session().await?;
        let fresh = Arc::new(Remote::open(remote.connection.clone(), channel).await?);
        Ok(spare.insert(fresh).clone())
    }

    /// Runs `work` for each item. After an error or a cancellation the others
    /// are asked to stop, and get the time to remove their temporary files.
    async fn each<T, F: std::future::Future<Output = Result<()>>>(
        &self,
        items: impl IntoIterator<Item = T>,
        work: impl Fn(T) -> F,
    ) -> Result<()> {
        let failure = Mutex::new(None);
        let (failure_ref, work) = (&failure, &work);
        stream::iter(items)
            .for_each_concurrent(FILES_AT_ONCE, |item| async move {
                if self.stop.is_cancelled() {
                    return;
                }
                if let Err(error) = work(item).await {
                    failure_ref.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(error);
                    self.stop.cancel();
                }
            })
            .await;
        match failure.into_inner().unwrap_or_else(|e| e.into_inner()) {
            Some(error) => Err(error),
            None if self.stop.is_cancelled() => Err(Error::Cancelled),
            None => Ok(()),
        }
    }
}

/// One file of a job, with its own count of copied bytes.
struct Part<'a> {
    job: &'a Progress,
    group: &'a Group,
    copied: AtomicU64,
}

impl<'a> Part<'a> {
    fn new(job: &'a Progress, group: &'a Group) -> Self {
        Self { job, group, copied: AtomicU64::new(0) }
    }

    async fn ready(&self) -> Result<()> {
        tokio::select! {
            biased;
            () = self.group.stop.cancelled() => Err(Error::Cancelled),
            ready = self.job.ready() => ready,
        }
    }

    async fn pace(&self, bytes: usize) -> Result<()> {
        tokio::select! {
            biased;
            () = self.group.stop.cancelled() => Err(Error::Cancelled),
            ready = self.job.pace(bytes) => ready,
        }
    }

    async fn replace(&self, remote: &Remote, failed: Option<&Arc<Remote>>) -> Result<Arc<Remote>> {
        self.group.replace(self.job, remote, failed).await
    }

    fn copied(&self) -> u64 {
        self.copied.load(Ordering::Relaxed)
    }

    fn advance(&self, bytes: usize) {
        self.copied.fetch_add(bytes as u64, Ordering::Relaxed);
        self.job.advance(bytes);
    }

    /// Goes back, or on, to what the other side is known to have.
    fn resume_at(&self, offset: u64) {
        let before = self.copied.swap(offset, Ordering::Relaxed);
        if offset >= before {
            self.job.done.fetch_add(offset - before, Ordering::Relaxed);
        } else {
            self.job.done.fetch_sub(before - offset, Ordering::Relaxed);
        }
    }
}

async fn copy(
    reader: &mut (impl AsyncRead + Unpin),
    writer: &mut (impl AsyncWrite + Unpin),
    progress: &Part<'_>,
) -> Result<()> {
    let mut buffer = vec![0u8; CHUNK];
    loop {
        progress.ready().await?;
        let read = tokio::select! {
            read = reader.read(&mut buffer) => read.map_err(copy_error)?,
            () = progress.group.stop.cancelled() => return Err(Error::Cancelled),
        };
        if read == 0 {
            break;
        }
        progress.pace(read).await?;
        tokio::select! {
            written = writer.write_all(&buffer[..read]) => written.map_err(copy_error)?,
            () = progress.group.stop.cancelled() => return Err(Error::Cancelled),
        }
        progress.advance(read);
    }
    writer.shutdown().await.map_err(copy_error)?;
    Ok(())
}

async fn verify_prefix(a: &mut (impl AsyncRead + Unpin), b: &mut (impl AsyncRead + Unpin), bytes:u64, progress:&Progress) -> Result<()> {
    verify_prefix_with(a, b, bytes, progress, |_| {}).await
}

async fn verify_prefix_with(
    a: &mut (impl AsyncRead + Unpin),
    b: &mut (impl AsyncRead + Unpin),
    mut bytes: u64,
    progress: &Progress,
    mut verified: impl FnMut(&[u8]),
) -> Result<()> {
    let (mut left,mut right)=(vec![0;CHUNK],vec![0;CHUNK]);
    while bytes > 0 {
        progress.ready().await?;
        let n=bytes.min(CHUNK as u64) as usize;
        progress.pace(n).await?;
        a.read_exact(&mut left[..n]).await?;
        b.read_exact(&mut right[..n]).await?;
        if left[..n] != right[..n] { return Err(Error::Conflict); }
        verified(&left[..n]);
        bytes -= n as u64;
    }
    Ok(())
}

/// `name (n).ext`, keeping the extension.
fn numbered(name: &str, n: u32) -> String {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => format!("{stem} ({n}).{extension}"),
        _ => format!("{name} ({n})"),
    }
}

/// Makes a server-supplied name safe to create on this computer. A hostile
/// server could otherwise send names that escape the chosen folder.
pub fn local_name(name: &str) -> String {
    let mut safe: String = name
        .chars()
        .map(|c| {
            let reserved = cfg!(windows) && matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*');
            if c.is_control() || matches!(c, '/' | '\\') || reserved { '_' } else { c }
        })
        .collect();
    if cfg!(windows) {
        let trimmed = safe.trim_end_matches(['.', ' ']).len();
        safe.truncate(trimmed);
        let stem = safe.split('.').next().unwrap_or_default().to_ascii_uppercase();
        let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.ends_with(|c: char| c.is_ascii_digit()));
        if device {
            safe.insert(0, '_');
        }
    }
    if safe.is_empty() || safe == "." || safe == ".." { "_".into() } else { safe }
}

async fn download(
    remote: &Remote,
    source: &str,
    dir: &Path,
    on_conflict: OnConflict,
    progress: &Progress,
    pane: bool,
) -> Result<()> {
    let base = local_name(file_name(source));
    let mut target = dir.join(&base);
    if target.symlink_metadata().is_ok() {
        match on_conflict {
            OnConflict::Ask => return Err(Error::Exists(base)),
            OnConflict::Overwrite => {}
            OnConflict::Rename => {
                target = (1..).map(|n| dir.join(numbered(&base, n))).find(|p| p.symlink_metadata().is_err()).unwrap();
            }
        }
    }
    let meta = remote.sftp.metadata(source).await?;
    if !meta.is_dir() {
        progress.total.store(meta.size.unwrap_or(0), Ordering::Relaxed);
        let group = Group::new(progress);
        return download_file(remote, source, &target, &Part::new(progress, &group), pane).await;
    }

    // Links may point outside the folder or form loops, and devices and sockets
    // have no content to copy, so only folders and files are used below.
    let found = remote
        .walk(source, || if progress.cancel.is_cancelled() { Err(Error::Cancelled) } else { Ok(()) })
        .await?;
    progress.ready().await?;
    let local = |path: &str| path.split('/').fold(target.clone(), |to, name| to.join(local_name(name)));
    let create = async |to: &Path| {
        if pane { tokio::fs::create_dir(to).await } else { tokio::fs::create_dir_all(to).await }
    };
    create(&target).await?;
    for dir in found.iter().filter(|f| f.kind == FileType::Dir) {
        create(&local(&dir.path)).await?;
    }
    let files: Vec<_> = found.iter().filter(|f| f.kind == FileType::File).collect();
    progress.total.store(files.iter().map(|f| f.size).sum(), Ordering::Relaxed);
    let group = Group::new(progress);
    group
        .each(files, |file| {
            let (from, to) = (join(source, &file.path), local(&file.path));
            let part = Part::new(progress, &group);
            async move { download_file(remote, &from, &to, &part, pane).await }
        })
        .await
}

async fn download_file(
    remote: &Remote,
    source: &str,
    target: &Path,
    progress: &Part<'_>,
    exclusive: bool,
) -> Result<()> {
    let mut part = target.as_os_str().to_owned();
    part.push(format!(".{}.qshell-part", uuid::Uuid::new_v4()));
    let part = PathBuf::from(part);
    progress.ready().await?;
    let spare = progress.group.spare.lock().await.clone();
    let mut reader = spare.as_deref().unwrap_or(remote).sftp.open(source).await?;
    let before = reader.metadata().await?;
    let writer = tokio::fs::OpenOptions::new().create_new(true).read(true).write(true).open(&part).await?;
    let result = async {
        let mut writer=writer;
        let mut spare = spare;
        // A closed file channel need not mean that the SSH login is gone.
        // Only resume after a completed chunk, never retry the final rename.
        let mut attempt = 0;
        let mut result = copy(&mut reader, &mut writer, progress).await;
        while let Err(error) = result {
            let offset = progress.copied();
            // A file that had just begun may go on once others show that the
            // job works. On its own, no progress means that it never did.
            if progress.job.done() == 0 || before.mtime.is_none() || before.size.is_none() { return Err(error); }
            progress.job.retry(attempt, error).await?;
            attempt += 1;
            writer.flush().await?;
            if writer.metadata().await?.len() != offset { return Err(Error::Conflict); }
            let fresh = progress.replace(remote, spare.as_ref()).await?;
            let mut reader = fresh.sftp.open(source).await?;
            spare = Some(fresh);
            let now = reader.metadata().await?;
            if before.size != now.size || before.mtime != now.mtime { return Err(Error::Conflict); }
            // Size and mtime alone cannot distinguish same-second replacements.
            writer.rewind().await?;
            verify_prefix(&mut writer, &mut reader, offset, progress.job).await?;
            result = copy(&mut reader, &mut writer, progress).await;
        }
        if before.size.is_some_and(|n| n != progress.copied()) { return Err(Error::Conflict); }
        drop(writer);
        if exclusive {
            // Another queued copy may have published this name while we read.
            tokio::fs::hard_link(&part, target).await.map_err(|error| match error.kind() {
                std::io::ErrorKind::AlreadyExists => Error::Conflict,
                std::io::ErrorKind::Unsupported => Error::DownloadFilesystem,
                _ => error.into(),
            })?;
            let _ = tokio::fs::remove_file(&part).await;
        } else {
            tokio::fs::rename(&part, target).await?;
        }
        Ok(())
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&part).await;
    }
    result
}

async fn upload(
    remote: &Remote,
    source: &Path,
    dir: &str,
    on_conflict: OnConflict,
    progress: &Progress,
    pane: bool,
) -> Result<()> {
    let base = source
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Error::Invalid("this file name cannot be uploaded".into()))?;
    let mut target = join(dir, base);
    if remote.sftp.symlink_metadata(target.as_str()).await.is_ok() {
        match on_conflict {
            OnConflict::Ask => return Err(Error::Exists(base.into())),
            OnConflict::Overwrite => {}
            OnConflict::Rename => {
                let mut n = 1;
                loop {
                    target = join(dir, &numbered(base, n));
                    if remote.sftp.symlink_metadata(target.as_str()).await.is_err() {
                        break;
                    }
                    n += 1;
                }
            }
        }
    }
    let meta = tokio::fs::metadata(source).await?;
    if meta.is_file() {
        progress.total.store(meta.len(), Ordering::Relaxed);
        let group = Group::new(progress);
        return upload_file(remote, source, &target, &Part::new(progress, &group), pane).await;
    }

    let root = source.to_owned();
    let tree = tokio::task::spawn_blocking(move || scan(&root))
        .await
        .map_err(|e| Error::Invalid(e.to_string()))??;
    progress.total.store(tree.iter().map(|item| item.size).sum(), Ordering::Relaxed);
    progress.ready().await?;
    if pane { remote.sftp.create_dir(target.as_str()).await?; }
    else { ensure_dir(remote, &target).await?; }
    if !pane && remote.connection.exec("command -v tar && command -v gzip").await?.code == Some(0) {
        return upload_archive(remote, source, tree, &target, progress).await;
    }
    // Each folder comes before its contents.
    for dir in tree.iter().filter(|item| item.is_dir) {
        progress.ready().await?;
        let to = join(&target, &dir.path);
        if pane { remote.sftp.create_dir(to.as_str()).await?; }
        else { ensure_dir(remote, &to).await?; }
    }
    let files: Vec<_> = tree.iter().filter(|item| !item.is_dir).collect();
    let group = Group::new(progress);
    group
        .each(files, |item| {
            let (from, to) = (source.join(&item.path), join(&target, &item.path));
            let part = Part::new(progress, &group);
            async move { upload_file(remote, &from, &to, &part, pane).await }
        })
        .await
}

async fn ensure_dir(remote: &Remote, path: &str) -> Result<()> {
    match remote.sftp.metadata(path).await {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(Error::Exists(file_name(path).into())),
        Err(_) => Ok(remote.sftp.create_dir(path).await?),
    }
}

/// Standard SFTP rename refuses an existing destination; POSIX rename does not.
async fn publish(remote: &Remote, part: &str, target: &str, exclusive: bool) -> Result<()> {
    if !exclusive { return remote.replace(part, target).await; }
    remote.vacant(target).await?;
    Ok(remote.sftp.rename(part, target).await?)
}

async fn upload_file(
    remote: &Remote,
    source: &Path,
    target: &str,
    progress: &Part<'_>,
    exclusive: bool,
) -> Result<()> {
    use russh_sftp::protocol::OpenFlags;
    progress.ready().await?;
    let part = part_name(target);
    let mut reader = tokio::fs::File::open(source).await?;
    let before = reader.metadata().await?;
    // Only clean up a temporary path that we created exclusively.
    let mut recovered = progress.group.spare.lock().await.clone();
    let writer = recovered.as_deref().unwrap_or(remote).sftp.open_with_flags(part.as_str(), OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE).await?;
    let result = async {
        let mut writer=writer;
        let mut result = copy(&mut reader, &mut writer, progress).await;
        drop(writer);
        let mut attempt = 0;
        while let Err(error) = result {
            if progress.job.done() == 0 { return Err(error); }
            progress.job.retry(attempt, error).await?;
            attempt += 1;
            let fresh = progress.replace(remote, recovered.as_ref()).await?;
            let fresh = recovered.insert(fresh);
            let meta = fresh.sftp.symlink_metadata(part.as_str()).await?;
            let offset = meta.size.ok_or(Error::Conflict)?;
            if meta.file_type() != FileType::File || offset > before.len() || reader.metadata().await?.modified()? != before.modified()? {
                return Err(Error::Conflict);
            }
            // Pipelined SFTP writes may have been acknowledged out of order.
            // Verify the temporary prefix before appending to it.
            reader.rewind().await?;
            let mut dest = fresh.sftp.open_with_flags(part.as_str(), OpenFlags::READ | OpenFlags::WRITE).await?;
            verify_prefix(&mut reader, &mut dest, offset, progress.job).await?;
            if dest.metadata().await?.size != Some(offset) { return Err(Error::Conflict); }
            dest.seek(std::io::SeekFrom::Start(offset)).await?;
            progress.resume_at(offset);
            result = copy(&mut reader, &mut dest, progress).await;
        }
        if progress.copied() != before.len() {return Err(Error::Conflict);}
        publish(recovered.as_deref().unwrap_or(remote), &part, target, exclusive).await
    }
    .await;
    if result.is_err() {
        let _ = recovered.as_deref().unwrap_or(remote).sftp.remove_file(part.as_str()).await;
    }
    result
}

struct Item {
    /// Relative to the uploaded folder, with forward slashes.
    path: String,
    is_dir: bool,
    size: u64,
}

/// Lists a folder, parents before children. Links are skipped, which also
/// rules out loops.
fn scan(root: &Path) -> Result<Vec<Item>> {
    let mut items = vec![];
    let mut pending = vec![(root.to_owned(), String::new())];
    while let Some((dir, prefix)) = pending.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            #[cfg(windows)] {
                use std::os::windows::fs::MetadataExt;
                if entry.metadata()?.file_attributes() & 0x400 != 0 { continue; }
            }
            let kind = entry.file_type()?;
            let name = entry.file_name();
            let name = name
                .to_str()
                .ok_or_else(|| Error::Invalid("a file name in this folder cannot be uploaded".into()))?;
            let path = if prefix.is_empty() { name.to_owned() } else { format!("{prefix}/{name}") };
            if kind.is_dir() {
                pending.push((entry.path(), path.clone()));
                items.push(Item { path, is_dir: true, size: 0 });
            } else if kind.is_file() {
                items.push(Item { path, is_dir: false, size: entry.metadata()?.len() });
            }
        }
    }
    Ok(items)
}

pub fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// Streams the folder as one tar.gz and unpacks it on arrival, which is far
/// faster than SFTP for many small files.
async fn upload_archive(
    remote: &Remote,
    source: &Path,
    tree: Vec<Item>,
    target: &str,
    progress: &Progress,
) -> Result<()> {
    let channel = remote.connection.open_session().await?;
    channel.exec(true, format!("tar -xzf - -C {}", quote(target))).await?;
    let (mut reader, writer) = channel.split();
    let (sender, mut chunks) = tokio::sync::mpsc::channel::<Vec<u8>>(8);

    let source = source.to_owned();
    let cancel = progress.cancel.clone();
    let sizes: Vec<u64> = tree.iter().map(|i| i.size).collect();
    let (packed, mut packed_items) = tokio::sync::mpsc::unbounded_channel::<usize>();
    let packer = tokio::task::spawn_blocking(move || -> Result<()> {
        let sink = std::io::BufWriter::with_capacity(32 * 1024, ChunkSink(sender));
        let gzip = flate2::write::GzEncoder::new(sink, flate2::Compression::fast());
        let mut archive = tar::Builder::new(gzip);
        archive.follow_symlinks(false);
        for (index, item) in tree.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let from = source.join(&item.path);
            let mut header = tar::Header::new_gnu();
            let meta = std::fs::metadata(&from)?;
            header.set_metadata(&meta);
            if cfg!(windows) {
                header.set_mode(if item.is_dir { 0o755 } else { 0o644 });
            }
            if item.is_dir {
                header.set_entry_type(tar::EntryType::Directory);
                header.set_size(0);
                archive.append_data(&mut header, &item.path, std::io::empty())?;
            } else {
                // Pad or cut files that change size while being read, or the
                // archive would be corrupt.
                use std::io::Read;
                header.set_size(item.size);
                let file = std::fs::File::open(&from)?;
                let body = file.chain(std::io::repeat(0)).take(item.size);
                archive.append_data(&mut header, &item.path, body)?;
            }
            let _ = packed.send(index);
        }
        use std::io::Write;
        archive.into_inner()?.finish()?.flush()?;
        Ok(())
    });

    let send = async {
        while let Some(chunk) = chunks.recv().await {
            progress.pace(chunk.len()).await?;
            writer.data_bytes(chunk).await?;
            while let Ok(index) = packed_items.try_recv() {
                progress.advance(sizes[index] as usize);
            }
        }
        while let Ok(index) = packed_items.try_recv() {
            progress.advance(sizes[index] as usize);
        }
        packer.await.map_err(|e| Error::Invalid(e.to_string()))??;
        writer.eof().await?;
        Ok::<_, Error>(())
    };
    let receive = async {
        let (mut errors, mut code) = (Vec::new(), None);
        while let Some(message) = reader.wait().await {
            match message {
                ChannelMsg::ExtendedData { data, .. } if errors.len() < 4096 => {
                    errors.extend_from_slice(&data);
                }
                ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                _ => {}
            }
        }
        (errors, code)
    };
    tokio::pin!(send, receive);
    let mut sent = false;
    let (errors, code) = loop {
        tokio::select! {
            result = &mut send, if !sent => { result?; sent = true; }
            outcome = &mut receive => break outcome,
            () = progress.cancel.cancelled() => return Err(Error::Cancelled),
        }
    };
    if code == Some(0) && sent {
        return Ok(());
    }
    let message = String::from_utf8_lossy(&errors).trim().to_owned();
    Err(Error::Sftp(if message.is_empty() { "the server could not unpack the folder".into() } else { message }))
}

struct ChunkSink(tokio::sync::mpsc::Sender<Vec<u8>>);

impl std::io::Write for ChunkSink {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0
            .blocking_send(data.to_vec())
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_names_cannot_escape_the_download_folder() {
        for name in ["..", ".", "", "../../evil", "/etc/passwd", "a\\..\\b", "a\0b"] {
            let safe = local_name(name);
            assert!(!safe.contains(['/', '\\', '\0']) && safe != ".." && safe != "." && !safe.is_empty());
        }
        assert_eq!(local_name("报告 v1.pdf"), "报告 v1.pdf");
        #[cfg(windows)]
        {
            assert_eq!(local_name("nul.txt"), "_nul.txt");
            assert_eq!(local_name("C:evil"), "C_evil");
            assert_eq!(local_name("name. ."), "name");
        }
    }

    #[test]
    fn numbered_names_keep_the_extension() {
        assert_eq!(numbered("a.txt", 1), "a (1).txt");
        assert_eq!(numbered(".bashrc", 2), ".bashrc (2)");
        assert_eq!(numbered("README", 3), "README (3)");
    }

    #[tokio::test]
    async fn pause_wakes_on_cancel_and_mismatched_prefix_never_resumes() {
        let progress=Progress::new(CancellationToken::new());
        progress.paused.send_replace(true);
        assert!(tokio::time::timeout(Duration::from_millis(10),progress.ready()).await.is_err());
        progress.paused.send_replace(false);
        let mut left=&b"example"[..];
        let mut right=&b"examine"[..];
        verify_prefix(&mut left,&mut right,4,&progress).await.unwrap();
        assert!(matches!(verify_prefix(&mut left,&mut right,1,&progress).await,Err(Error::Conflict)));
        progress.paused.send_replace(true);
        progress.cancel.cancel();
        assert!(matches!(progress.ready().await,Err(Error::Cancelled)));
    }

    #[test]
    fn shell_quoting() {
        assert_eq!(quote("/tmp/it's $HOME"), r"'/tmp/it'\''s $HOME'");
    }
}
