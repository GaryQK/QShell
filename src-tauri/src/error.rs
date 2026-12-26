use serde::{ser::SerializeStruct, Serialize, Serializer};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid data: {0}")]
    Json(#[from] serde_json::Error),
    #[error("decryption failed")]
    Crypto,
    #[error("the vault is locked")]
    VaultLocked,
    #[error("a master password must be set first")]
    VaultSetupRequired,
    #[error("the vault key is missing from the system keychain")]
    VaultKeyLost,
    #[error("wrong password")]
    WrongPassword,
    #[error("system keychain unavailable: {0}")]
    Keychain(String),
    #[error("ssh error: {0}")]
    Ssh(String),
    #[error("the server closed the connection")]
    Dropped,
    #[error("the server rejected the login")]
    AuthFailed,
    #[error("the host key was not trusted")]
    HostKeyRejected,
    #[error("the private key cannot be read: {0}")]
    InvalidKey(String),
    #[error("ssh agent unavailable: {0}")]
    Agent(String),
    #[error("proxy error: {0}")]
    Proxy(String),
    #[error("file transfer error: {0}")]
    Sftp(String),
    #[error("the server rejected or ended the SFTP subsystem")]
    SftpUnavailable,
    #[error("SFTP startup timed out")]
    SftpStartTimeout,
    #[error("the SFTP channel closed")]
    SftpClosed,
    #[error("SFTP request timed out")]
    SftpTimeout,
    #[error("could not read this folder via SSH")]
    SshBrowse,
    #[error("SSH server refused port forwarding")]
    ForwardDenied,
    #[error("permission denied")]
    Denied,
    #[error("{0} already exists")]
    Exists(String),
    #[error("the download endpoint or file changed")]
    DownloadChanged,
    #[error("the download folder must allow hard links")]
    DownloadFilesystem,
    #[error("the upload source, destination or partial file has changed")]
    UploadChanged,
    #[error("the partial file is in use")]
    DownloadBusy,
    #[error("the saved host no longer matches this SSH login")]
    MonitorChanged,
    #[error("the file changed on the server")]
    Conflict,
    #[error("the file is larger than 2 MB")]
    TooLarge,
    #[error("the file is not UTF-8 text")]
    NotText,
    #[error("{0}")]
    Command(String),
    #[error("{0} is not available on this server")]
    Unsupported(&'static str),
    #[error("sudo needs a password")]
    NeedsSudo,
    #[error("sync error: {0}")]
    Sync(String),
    #[error("the sync server rejected the user name or password")]
    SyncLogin,
    #[error("the sync passphrase does not match the existing data")]
    SyncPassphrase,
    #[error("the remote command timed out")]
    CommandTimeout,
    #[error("this proxy command has not been approved on this device")]
    CommandNotApproved,
    #[error("the connection timed out")]
    Timeout,
    #[error("cancelled")]
    Cancelled,
    #[error("{0} not found")]
    NotFound(&'static str),
    #[error("{0}")]
    Invalid(String),
}

impl From<russh::Error> for Error {
    fn from(error: russh::Error) -> Self {
        match error {
            russh::Error::Disconnect | russh::Error::HUP => Self::Dropped,
            other => Self::Ssh(other.to_string()),
        }
    }
}

impl Error {
    /// Stable identifier the frontend uses to pick a localized message.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Db(_) => "db",
            Self::Io(_) => "io",
            Self::Json(_) => "json",
            Self::Crypto => "crypto",
            Self::VaultLocked => "vault_locked",
            Self::VaultSetupRequired => "vault_setup_required",
            Self::VaultKeyLost => "vault_key_lost",
            Self::WrongPassword => "wrong_password",
            Self::Keychain(_) => "keychain",
            Self::Ssh(_) => "ssh",
            Self::Dropped => "dropped",
            Self::AuthFailed => "auth_failed",
            Self::HostKeyRejected => "host_key_rejected",
            Self::InvalidKey(_) => "invalid_key",
            Self::Agent(_) => "agent",
            Self::Proxy(_) => "proxy",
            Self::Sftp(_) => "sftp",
            Self::SftpUnavailable => "sftp_unavailable",
            Self::SftpStartTimeout => "sftp_start_timeout",
            Self::SftpClosed => "sftp_closed",
            Self::SftpTimeout => "sftp_timeout",
            Self::SshBrowse => "ssh_browse",
            Self::ForwardDenied => "forward_denied",
            Self::Denied => "denied",
            Self::Exists(_) => "exists",
            Self::DownloadChanged => "download_changed",
            Self::DownloadFilesystem => "download_filesystem",
            Self::UploadChanged => "upload_changed",
            Self::DownloadBusy => "download_busy",
            Self::MonitorChanged => "monitor_changed",
            Self::Conflict => "conflict",
            Self::TooLarge => "too_large",
            Self::NotText => "not_text",
            Self::Command(_) => "command",
            Self::Unsupported(_) => "unsupported",
            Self::NeedsSudo => "needs_sudo",
            Self::Sync(_) => "sync",
            Self::SyncLogin => "sync_login",
            Self::SyncPassphrase => "sync_passphrase",
            Self::CommandTimeout => "command_timeout",
            Self::CommandNotApproved => "command_not_approved",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::NotFound(_) => "not_found",
            Self::Invalid(_) => "invalid",
        }
    }
}

impl PartialEq for Error {
    fn eq(&self, other: &Self) -> bool {
        self.code() == other.code() && self.to_string() == other.to_string()
    }
}

impl Eq for Error {}

/// Only needed because transfer updates are cloned; keeps the code and text.
impl Clone for Error {
    fn clone(&self) -> Self {
        match self {
            Self::Exists(name) => Self::Exists(name.clone()),
            Self::DownloadChanged => Self::DownloadChanged,
            Self::DownloadFilesystem => Self::DownloadFilesystem,
            Self::UploadChanged => Self::UploadChanged,
            Self::DownloadBusy => Self::DownloadBusy,
            Self::Denied => Self::Denied,
            Self::Timeout => Self::Timeout,
            Self::SftpClosed => Self::SftpClosed,
            Self::SftpTimeout => Self::SftpTimeout,
            Self::Cancelled => Self::Cancelled,
            Self::NotFound(what) => Self::NotFound(what),
            other => Self::Sftp(other.to_string()),
        }
    }
}

impl Serialize for Error {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("Error", 2)?;
        state.serialize_field("code", self.code())?;
        state.serialize_field("message", &self.to_string())?;
        state.end()
    }
}
