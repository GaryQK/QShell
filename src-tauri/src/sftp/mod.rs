//! Remote file browsing and editing over SFTP.

pub mod browse;
mod actions;
mod editor;
pub use editor::TextFile;
pub mod transfer;

use std::{collections::HashMap, sync::Arc, time::Duration};

use futures_util::{stream, StreamExt, TryStreamExt};
use russh::{client::Msg, Channel, ChannelMsg};
use russh_sftp::{
    client::{error::Error as SftpError, Config, RawSftpSession, SftpSession},
    protocol::{FileAttributes, FileType, OpenFlags, SftpString, StatusCode},
};
use serde::Serialize;
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, sync::OnceCell, time::timeout};

use crate::{
    db::Db,
    error::{Error, Result},
    ssh::{client::Connection, prompt::Prompter, Sessions},
    vault::Vault,
};

pub const MAX_EDIT_BYTES: u64 = 2 * 1024 * 1024;

impl From<SftpError> for Error {
    fn from(error: SftpError) -> Self {
        match &error {
            SftpError::Status(status) => match status.status_code {
                StatusCode::NoConnection | StatusCode::ConnectionLost => Self::SftpClosed,
                StatusCode::PermissionDenied => Self::Denied,
                StatusCode::NoSuchFile => Self::NotFound("file"),
                _ => Self::Sftp(error.to_string()),
            },
            SftpError::Timeout => Self::SftpTimeout,
            SftpError::IO(_) | SftpError::UnexpectedBehavior(_) => Self::SftpClosed,
            _ => Self::Sftp(error.to_string()),
        }
    }
}

/// Fills the 2 MB window that servers grant a channel. Uploads over distant
/// connections would otherwise mostly wait for confirmations.
const WRITES_IN_FLIGHT: usize = 64;

/// Servers send about 100 names per request. A folder that itself takes up more
/// than this holds several hundred, which is worth a channel of its own.
const LARGE_FOLDER: u64 = 16 * 1024;
const LISTER_IDLE: Duration = Duration::from_secs(30);

/// A second SFTP channel for large folders. It can have many requests under way
/// at once, which the high-level session does not offer.
struct Lister {
    raw: Arc<RawSftpSession>,
    used: std::time::Instant,
}

impl Drop for Lister {
    fn drop(&mut self) {
        let _ = self.raw.close_session();
    }
}

pub struct Remote {
    pub sftp: SftpSession,
    /// SFTP reports numeric ids only, so names come from these files.
    names: OnceCell<(HashMap<u32, String>, HashMap<u32, String>)>,
    lister: Arc<tokio::sync::Mutex<Option<Lister>>>,
    pub connection: Arc<Connection>,
    edits: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct FileSession {
    remote: Option<Arc<Remote>>,
    // Keep the login alive for retry / read-only browsing even if SFTP failed.
    connection: Option<Arc<Connection>>,
}

type Slot = Arc<tokio::sync::Mutex<FileSession>>;

/// One SFTP channel per target, shared by the browser and transfers.
#[derive(Default)]
pub struct Files(std::sync::Mutex<HashMap<String, Slot>>);

impl Files {
    fn slot(&self, target: &str) -> Slot {
        let mut slots = self.0.lock().unwrap_or_else(|e| e.into_inner());
        slots.entry(target.to_owned()).or_default().clone()
    }

    /// Serialize channel setup per target, not globally. Keep a strong reference
    /// to the SSH login before requesting SFTP: the session pool holds only weak ones.
    pub async fn get(
        &self,
        sessions: &Sessions,
        db: &Arc<Db>,
        vault: &Vault,
        prompter: Arc<dyn Prompter>,
        target: &str,
    ) -> Result<Arc<Remote>> {
        let slot = self.slot(target);
        let mut slot = slot.lock().await;
        if let Some(remote) = slot.remote.as_ref().filter(|r| !r.connection.is_closed()) {
            return Ok(remote.clone());
        }
        let (connection, channel) = sessions.open_session(db, vault, prompter, target).await?;
        slot.connection = Some(connection.clone());
        let remote = Arc::new(Remote::open(connection, channel).await?);
        slot.remote = Some(remote.clone());
        Ok(remote)
    }

    /// Only listing is safe to replay. Reopen a stale channel once on the
    /// same login, never retry a write or invalidate a newer browser's channel.
    pub async fn list(&self, target: &str, mut remote: Arc<Remote>, path: &str) -> Result<Listing> {
        let slot = self.slot(target);
        let mut dir = path;
        let mut retried = false;
        loop {
            let error = match remote.list(dir).await {
                Err(e @ (Error::SftpClosed | Error::SftpTimeout)) => e,
                result => return result,
            };
            let mut state = slot.lock().await;
            let Some(current) = &state.remote else { return Err(error) };
            if !Arc::ptr_eq(current, &remote) {
                // Another view may already have replaced the failed channel.
                if retried || !Arc::ptr_eq(&current.connection, &remote.connection) {
                    return Err(error);
                }
                remote = current.clone();
                retried = true;
                continue;
            }
            state.remote = None;
            if retried || remote.connection.is_closed() {
                return Err(error);
            }
            if matches!(error, Error::SftpTimeout) {
                if !path.is_empty() {
                    return Err(error);
                }
                // Some NAS accounts have no usable home / REALPATH response.
                dir = "/";
            }
            retried = true;
            let connection = remote.connection.clone();
            drop(remote);
            let channel = connection.open_session().await?;
            remote = Arc::new(Remote::open(connection, channel).await?);
            state.remote = Some(remote.clone());
        }
    }

    /// Running transfers hold their own reference and are not interrupted.
    pub fn close(&self, target: &str) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(target);
    }
}

/// How many small requests, such as removing a file, are under way at once.
/// One after the other, each would take a round trip to the server.
const AT_ONCE: usize = 32;
const MAX_DEPTH: usize = 200;
const MAX_ITEMS: usize = 1_000_000;

/// An item below a folder.
pub(crate) struct Found {
    /// Relative to the folder, with forward slashes.
    pub path: String,
    pub depth: usize,
    pub kind: FileType,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_link: bool,
    pub size: u64,
    pub modified: Option<u32>,
    pub mode: Option<u32>,
    pub owner: String,
    pub group: String,
    /// The name is not valid UTF-8, so the entry can be shown but not used.
    pub unreadable: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub path: String,
    pub entries: Vec<Entry>,
}

pub fn join(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

pub fn file_name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or_default()
}

fn check_name(name: &str) -> Result<()> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']) {
        return Err(Error::Invalid("enter a valid file name".into()));
    }
    Ok(())
}

/// Blocks destructive calls on the root or on paths that climb upwards.
fn check_target(path: &str) -> Result<()> {
    let safe = path.starts_with('/') && path.split('/').all(|part| part != "..");
    if !safe || file_name(path).is_empty() || file_name(path) == "." {
        return Err(Error::Invalid("this path cannot be changed".into()));
    }
    Ok(())
}

fn name_of(names: &HashMap<u32, String>, id: Option<u32>) -> String {
    id.map(|id| names.get(&id).cloned().unwrap_or_else(|| id.to_string())).unwrap_or_default()
}

/// Reads the name and id columns shared by /etc/passwd and /etc/group.
async fn read_names(sftp: &SftpSession, path: &str) -> HashMap<u32, String> {
    let Ok(file) = sftp.open(path).await else { return HashMap::new() };
    let mut bytes = vec![];
    if file.take(1024 * 1024).read_to_end(&mut bytes).await.is_err() {
        return HashMap::new();
    }
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(':');
            let name = fields.next()?.to_owned();
            Some((fields.nth(1)?.parse().ok()?, name))
        })
        .collect()
}

// ChannelStream only delivers data; once converted it would silently discard
// SSH_MSG_CHANNEL_FAILURE, leaving SFTP waiting for a version that never comes.
pub(crate) async fn start_subsystem(mut channel: Channel<Msg>, name: &str) -> Result<SftpSession> {
    timeout(Duration::from_secs(12), async {
        channel.request_subsystem(true, name).await?;
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Success) => break,
                Some(ChannelMsg::WindowAdjusted { .. } | ChannelMsg::ExtendedData { .. }) => continue,
                _ => {
                    let _ = channel.close().await;
                    return Err(Error::SftpUnavailable);
                }
            }
        }
        let config = Config { max_concurrent_writes: WRITES_IN_FLIGHT, ..Default::default() };
        SftpSession::new_with_config(channel.into_stream(), config).await.map_err(|e| match e {
            SftpError::Timeout => Error::SftpStartTimeout,
            SftpError::UnexpectedBehavior(_) | SftpError::IO(_) => Error::SftpUnavailable,
            other => other.into(),
        })
    }).await.map_err(|_| Error::SftpStartTimeout)?
}

impl Remote {
    pub async fn open(connection: Arc<Connection>, channel: Channel<Msg>) -> Result<Self> {
        let sftp = start_subsystem(channel, "sftp").await?;
        // Counts from sending a request, so it must cover a full window of
        // uploaded data on a slow line.
        sftp.set_timeout(60);
        Ok(Self { sftp, names: OnceCell::new(), lister: Default::default(), connection, edits: Default::default() })
    }

    /// An empty path means initial navigation. Only then may we substitute the
    /// SFTP root; an explicit missing directory must be reported to the caller.
    pub async fn list(&self, path: &str) -> Result<Listing> {
        if !path.is_empty() {
            return self.list_dir(path).await;
        }
        // A missing or restricted home is not a transport failure. Try the
        // SFTP root directly, without asking the server to resolve it again.
        match self.list_dir(".").await {
            Err(Error::NotFound(_) | Error::Denied | Error::Sftp(_)) => self.list_dir("/").await,
            result => result,
        }
    }

    async fn read_folder(&self, path: &str, large: bool) -> Result<Vec<(SftpString, FileAttributes)>> {
        if large {
            match self.read_large_folder(path).await {
                Err(e @ (Error::Denied | Error::NotFound(_) | Error::Invalid(_))) => return Err(e),
                // The server may not allow another channel. The usual way works.
                Err(_) => {}
                found => return found,
            }
        }
        let listed = self.sftp.read_dir(path).await?;
        Ok(listed.map(|item| (item.file_name(), item.metadata())).collect())
    }

    /// Asks for many batches of names at once instead of one after the other.
    async fn read_large_folder(&self, path: &str) -> Result<Vec<(SftpString, FileAttributes)>> {
        let raw = self.lister().await?;
        let handle = raw.opendir(path).await?.handle;
        let mut found = Vec::new();
        let mut width = 8;
        let result = 'reading: loop {
            let mut replies: stream::FuturesUnordered<_> =
                (0..width).map(|_| raw.readdir(handle.clone())).collect();
            let mut finished = false;
            while let Some(reply) = replies.next().await {
                match reply {
                    Ok(_) if found.len() > MAX_ITEMS => {
                        break 'reading Err(Error::Invalid("the folder has too many items".into()));
                    }
                    Ok(names) => found.extend(names.files.into_iter().map(|f| (f.filename, f.attrs))),
                    Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => finished = true,
                    Err(e) => break 'reading Err(e.into()),
                }
            }
            if finished {
                break Ok(found);
            }
            width = 32;
        };
        tokio::spawn(async move {
            let _ = raw.close(handle).await;
        });
        result
    }

    async fn lister(&self) -> Result<Arc<RawSftpSession>> {
        let mut slot = self.lister.lock().await;
        if let Some(lister) = slot.as_mut() {
            lister.used = std::time::Instant::now();
            return Ok(lister.raw.clone());
        }
        let raw = timeout(Duration::from_secs(8), async {
            let mut channel = self.connection.open_session().await?;
            channel.request_subsystem(true, "sftp").await?;
            while !matches!(channel.wait().await, Some(ChannelMsg::Success)) {
                if self.connection.is_closed() {
                    return Err(Error::SftpUnavailable);
                }
            }
            let raw = RawSftpSession::new(channel.into_stream());
            raw.init().await?;
            Ok(Arc::new(raw))
        }).await.map_err(|_| Error::SftpStartTimeout)??;
        *slot = Some(Lister { raw: raw.clone(), used: std::time::Instant::now() });
        // Servers limit the channels per login, so give this one back soon.
        let slot = Arc::downgrade(&self.lister);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(LISTER_IDLE).await;
                let Some(slot) = slot.upgrade() else { return };
                let mut slot = slot.lock().await;
                if slot.as_ref().is_none_or(|l| l.used.elapsed() >= LISTER_IDLE) {
                    *slot = None;
                    return;
                }
            }
        });
        Ok(raw)
    }

    async fn list_dir(&self, path: &str) -> Result<Listing> {
        // Everything that does not depend on an earlier answer is asked at once.
        let read = async {
            let (path, folder) = if path == "/" {
                (path.to_owned(), None)
            } else {
                timeout(Duration::from_secs(8), async {
                    let (path, folder) =
                        tokio::join!(self.sftp.canonicalize(path), self.sftp.metadata(path));
                    Ok::<_, Error>((path?.to_string_lossy().into_owned(), folder.ok()))
                }).await.map_err(|_| Error::SftpTimeout)??
            };
            let large = folder.and_then(|f| f.size).is_some_and(|size| size > LARGE_FOLDER);
            Ok::<_, Error>((self.read_folder(&path, large).await?, path))
        };
        // Optional metadata must not hold up browsing a restricted filesystem.
        // Cache even an empty lookup for this channel. A restricted NAS may never
        // expose /etc; numeric IDs are sufficient and avoid a delay on each visit.
        let names = self.names.get_or_init(|| async {
            timeout(Duration::from_millis(800), async {
                tokio::join!(read_names(&self.sftp, "/etc/passwd"), read_names(&self.sftp, "/etc/group"))
            }).await.unwrap_or_default()
        });
        let (read, (users, groups)) = tokio::join!(read, names);
        let (listed, path) = read?;
        let mut entries = Vec::new();
        for (raw, meta) in listed {
            let name = raw.to_string_lossy().into_owned();
            if name == "." || name == ".." {
                continue;
            }
            entries.push(Entry {
                unreadable: raw.to_str().is_err(),
                is_dir: meta.file_type() == FileType::Dir,
                is_link: meta.file_type() == FileType::Symlink,
                size: meta.size.unwrap_or(0),
                modified: meta.mtime,
                mode: meta.permissions.map(|p| p & 0o7777),
                owner: name_of(users, meta.uid),
                group: name_of(groups, meta.gid),
                path: join(&path, &name),
                name,
            });
        }
        // Bound both concurrency and total wait for slow or dangling links.
        let links = entries.iter_mut().filter(|e| e.is_link && !e.unreadable);
        let follow = stream::iter(links).for_each_concurrent(32, |entry| async {
            if let Ok(meta) = self.sftp.metadata(entry.path.as_str()).await {
                entry.is_dir = meta.is_dir();
                entry.size = meta.size.unwrap_or(0);
            }
        });
        let _ = timeout(Duration::from_secs(2), follow).await;
        entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
        Ok(Listing { path, entries })
    }

    pub async fn create_dir(&self, dir: &str, name: &str) -> Result<()> {
        check_name(name)?;
        Ok(self.sftp.create_dir(join(dir, name)).await?)
    }

    pub async fn create_file(&self, dir: &str, name: &str) -> Result<()> {
        check_name(name)?;
        let flags = OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE;
        let mut file = self.sftp.open_with_flags(join(dir, name), flags).await?;
        file.shutdown().await?;
        Ok(())
    }

    pub async fn rename(&self, path: &str, name: &str) -> Result<()> {
        check_target(path)?;
        check_name(name)?;
        let dir = &path.trim_end_matches('/')[..path.trim_end_matches('/').len() - file_name(path).len()];
        let target = join(dir, name);
        if self.sftp.symlink_metadata(target.as_str()).await.is_ok() {
            return Err(Error::Exists(name.into()));
        }
        Ok(self.sftp.rename(path, target).await?)
    }

    pub async fn chmod(&self, path: &str, mode: u32) -> Result<()> {
        check_target(path)?;
        let attributes =
            FileAttributes { permissions: Some(mode & 0o7777), ..FileAttributes::empty() };
        Ok(self.sftp.set_metadata(path, attributes).await?)
    }

    /// Deletes files and whole directories. Links are removed, never followed.
    pub async fn delete(&self, path: &str) -> Result<()> {
        check_target(path)?;
        if !self.sftp.symlink_metadata(path).await?.is_dir() {
            return Ok(self.sftp.remove_file(path).await?);
        }
        let root = path.trim_end_matches('/');
        let found = self.walk(root, || Ok(())).await?;
        let (dirs, files): (Vec<_>, Vec<_>) = found.into_iter().partition(|f| f.kind == FileType::Dir);
        stream::iter(files.into_iter().map(Ok::<_, Error>))
            .try_for_each_concurrent(AT_ONCE, |file| async move {
                Ok(self.sftp.remove_file(join(root, &file.path)).await?)
            })
            .await?;
        // A folder can only go once those below it are gone.
        let deepest = dirs.iter().map(|d| d.depth).max().unwrap_or(0);
        for depth in (0..=deepest).rev() {
            stream::iter(dirs.iter().filter(|d| d.depth == depth).map(Ok::<_, Error>))
                .try_for_each_concurrent(AT_ONCE, |dir| async move {
                    Ok(self.sftp.remove_dir(join(root, &dir.path)).await?)
                })
                .await?;
        }
        Ok(self.sftp.remove_dir(root).await?)
    }

    /// Lists everything below a folder, each folder before its contents. Links
    /// are reported but never followed. `proceed` can stop a long listing.
    pub(crate) async fn walk(
        &self,
        root: &str,
        proceed: impl Fn() -> Result<()>,
    ) -> Result<Vec<Found>> {
        let mut found: Vec<Found> = vec![];
        let mut level = vec![(String::new(), false)];
        let mut depth = 0;
        while !level.is_empty() {
            let mut below = vec![];
            let mut listings = stream::iter(level.into_iter().map(|(folder, large)| async move {
                let path = if folder.is_empty() { root.to_owned() } else { join(root, &folder) };
                self.read_folder(&path, large).await.map(|items| (folder, items))
            }))
            .buffer_unordered(8);
            while let Some(listing) = listings.next().await {
                proceed()?;
                let (folder, items) = listing?;
                for (raw, meta) in items {
                    let name = raw.to_str().map_err(|_| {
                        Error::Invalid("the folder contains a file name that is not UTF-8".into())
                    })?;
                    if name == "." || name == ".." {
                        continue;
                    }
                    // A name with a slash would lead out of the folder.
                    check_name(name)?;
                    let path = if folder.is_empty() { name.to_owned() } else { join(&folder, name) };
                    let (kind, size) = (meta.file_type(), meta.size.unwrap_or(0));
                    if kind == FileType::Dir {
                        below.push((path.clone(), size > LARGE_FOLDER));
                    }
                    found.push(Found { path, depth, kind, size });
                }
            }
            // No real tree is like this, but a hostile server can invent one
            // that never ends.
            if depth >= MAX_DEPTH || found.len() > MAX_ITEMS {
                return Err(Error::Invalid("the folder has too many or too deeply nested items".into()));
            }
            level = below;
            depth += 1;
        }
        Ok(found)
    }

    /// Moves a finished temporary file into place, keeping the old file's
    /// permissions and, where allowed, its owner.
    pub(crate) async fn replace(&self, part: &str, path: &str) -> Result<()> {
        if let Ok(old) = self.sftp.metadata(path).await {
            let owner = FileAttributes { uid: old.uid, gid: old.gid, ..FileAttributes::empty() };
            let _ = self.sftp.set_metadata(part, owner).await;
            let mode = FileAttributes {
                permissions: old.permissions.map(|p| p & 0o7777),
                ..FileAttributes::empty()
            };
            self.sftp.set_metadata(part, mode).await?;
        }
        if self.sftp.posix_rename(part, path).await? {
            return Ok(());
        }
        // Servers without the extension refuse to rename over a file.
        let _ = self.sftp.remove_file(path).await;
        Ok(self.sftp.rename(part, path).await?)
    }
}

/// A hidden sibling name, unique so that parallel writers cannot collide.
pub(crate) fn part_name(path: &str) -> String {
    let name = file_name(path);
    let dir = &path[..path.len() - name.len()];
    let id = uuid::Uuid::new_v4().simple().to_string();
    format!("{dir}.{name}.{}.qshell-part", &id[..8])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destructive_paths_are_checked() {
        for bad in ["/", "", "//", "/a/..", "/../etc", "relative", "/a/."] {
            assert!(check_target(bad).is_err(), "{bad:?}");
        }
        for good in ["/a", "/a/b/", "/a/..b"] {
            assert!(check_target(good).is_ok(), "{good:?}");
        }
        assert!(check_name("a/b").is_err());
        assert!(check_name("..").is_err());
    }

    #[test]
    fn sftp_timeouts_do_not_report_ssh_login_failures() {
        assert_eq!(Error::from(SftpError::Timeout).code(), "sftp_timeout");
        assert_eq!(Error::SftpStartTimeout.code(), "sftp_start_timeout");
        assert_eq!(Error::Timeout.code(), "timeout");
    }

    #[test]
    fn path_helpers() {
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(join("/a/", "b"), "/a/b");
        assert_eq!(file_name("/a/b/"), "b");
        let part = part_name("/etc/app.conf");
        assert!(part.starts_with("/etc/.app.conf.") && part.ends_with(".qshell-part"), "{part}");
    }
}
