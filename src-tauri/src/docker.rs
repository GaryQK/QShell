//! Talks to the Docker Engine API through SSH.
//!
//! The socket is forwarded directly when the user may open it. Otherwise
//! `docker system dial-stdio` carries the same API over a command channel,
//! with sudo if needed, so there is only one protocol to support.

use std::{
    collections::HashMap,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::{Duration, Instant},
};

use http_body_util::{BodyExt, Full};
use hyper::{
    body::{Bytes, Incoming},
    Method, Request, Response,
};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::{
    error::{Error, Result},
    ops::{self, Root, Sudo},
    sftp::transfer::quote,
    ssh::client::{Connection, ExecOutput},
};

pub mod report;

const SOCKET: &str = "/var/run/docker.sock";

/// Commands sent over SSH and through sudo get a short search path. Synology,
/// QNAP and snap keep Docker elsewhere, so look there as well.
const FIND: &str = r#"for d in /usr/local/bin /opt/bin /snap/bin /var/packages/*/target/usr/bin /var/packages/*/target/bin /share/*/.qpkg/container-station/bin; do
[ -x "$d/docker" ] && PATH="$PATH:$d"
done
export PATH
COMPOSE="docker compose"
"#;

/// Prepares a shell script that uses `docker`. It can also run `$COMPOSE`,
/// which falls back to the older standalone docker-compose.
pub fn script(command: &str) -> String {
    let choose = if command.contains("$COMPOSE") {
        "docker compose version >/dev/null 2>&1 || COMPOSE=docker-compose\n"
    } else {
        ""
    };
    format!("{FIND}{choose}{command}")
}

fn shell(command: &str) -> String {
    format!("sh -c {}", quote(&script(command)))
}

/// Whether the user may talk to Docker without sudo.
pub async fn is_direct(connection: &Connection) -> Result<bool> {
    let mut known = connection.checks.docker_direct.lock().await;
    if let Some(direct) = known.get() {
        return Ok(direct);
    }
    let output = connection.exec(&shell("docker info >/dev/null 2>&1")).await?;
    Ok(known.set(output.code == Some(0)))
}

/// Runs a Docker script, as root when the user has no access of their own.
pub async fn run(
    connection: &Connection,
    sudo: &Sudo,
    target: &str,
    command: &str,
    input: &[u8],
) -> Result<ExecOutput> {
    if is_direct(connection).await? {
        connection.exec_with(&shell(command), input).await
    } else {
        sudo.run(connection, target, &script(command), input).await
    }
}

/// Only sudo itself should request a password. The elevated shell signals
/// separately when it is safe to forward keystrokes to the container.
pub const SUDO_PROMPT: &str = "\u{1}qshell-sudo\u{1}";
pub const READY: &str = "\u{1}qshell-ready\u{1}";

/// The command for a terminal inside a container, and the password to send
/// after [`SUDO_PROMPT`] if there is one.
pub async fn enter(
    connection: &Connection,
    sudo: &Sudo,
    target: &str,
    container: &str,
) -> Result<(String, Option<Zeroizing<String>>)> {
    let run = enter_script(container)?;
    if is_direct(connection).await? {
        return Ok((shell(&run), None));
    }
    if connection.exec("sudo -n true").await?.code == Some(0) {
        return Ok((format!("sudo -n {}", shell(&run)), None));
    }
    match sudo.password(connection, target).await {
        Ok(password) => {
            let inner = shell(&format!("stty echo && printf '{READY}' && {run}"));
            let outer = format!("stty -echo && exec sudo -k -S -p '{SUDO_PROMPT}' {inner}");
            Ok((format!("sh -c {}", quote(&outer)), Some(password)))
        }
        // sudo then asks in the terminal itself.
        Err(Error::NeedsSudo) => Ok((format!("sudo {}", shell(&run)), None)),
        Err(error) => Err(error),
    }
}

fn enter_script(container: &str) -> Result<String> {
    if container.is_empty() || !container.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Invalid("invalid container id".into()));
    }
    Ok(format!(
        "exec docker exec -it {container} sh -c 'command -v bash >/dev/null && exec bash || exec sh'"
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    Socket,
    Command,
    Sudo,
    SudoPassword,
}

type Sender = hyper::client::conn::http1::SendRequest<Full<Bytes>>;

/// One HTTP connection to the daemon. Dropping it closes its SSH channel.
struct Link {
    sender: Sender,
    _driver: tokio::task::JoinSet<()>,
    /// Keeps the SSH connection open while the link is in use.
    connection: Arc<Connection>,
}

struct Idle {
    link: Link,
    since: Instant,
}

/// Longer than the pause between two rounds of container readings.
const KEEP_IDLE: Duration = Duration::from_secs(20);
const MAX_IDLE: usize = 4;

/// Reuses links between requests. Without this, each request to a server that
/// needs sudo would start sudo and the Docker program again.
#[derive(Default)]
pub struct Docker {
    /// Which way of reaching the daemon worked for each target.
    access: Mutex<HashMap<String, Access>>,
    idle: Arc<Mutex<HashMap<String, Vec<Idle>>>>,
}

trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

/// A streaming response. Its link is closed with it, never reused.
struct Guarded {
    body: Incoming,
    _link: Link,
}

impl hyper::body::Body for Guarded {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<std::result::Result<hyper::body::Frame<Bytes>, hyper::Error>>> {
        Pin::new(&mut self.body).poll_frame(cx)
    }
}

// Only canonical, unescaped registry/repository:tag paths are emitted by the UI.
fn distribution_path(path: &str) -> bool {
    let Some(image) = path.strip_prefix("/distribution/").and_then(|s| s.strip_suffix("/json")) else { return false };
    let Some((name, tag)) = image.rsplit_once(':') else { return false };
    let Some((host, repo)) = name.split_once('/') else { return false };
    let (host, port) = host.split_once(':').unwrap_or((host, "443"));
    let word = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_');
    name.len() <= 255 && !host.is_empty() && !host.contains('_')
        && host.split('.').all(|label| !label.is_empty() && label.bytes().all(word))
        && port.bytes().all(|c| c.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|p| p != 0)
        && repo.split('/').all(|part| part.starts_with(|c: char| c.is_ascii_alphanumeric()) && part.bytes().all(word))
        && tag.len() <= 128 && tag.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') && tag.bytes().all(word)
}

/// Return only the descriptor digest, not the registry response or a config ID.
fn distribution_digest(bytes: &[u8]) -> Result<Value> {
    let value: Value = serde_json::from_slice(bytes)?;
    let digest = value["Descriptor"]["digest"].as_str().filter(|s| {
        s.strip_prefix("sha256:").is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
    });
    Ok(Value::from(digest))
}

fn check_path(path: &str) -> Result<()> {
    let clean = path.starts_with('/') && path.bytes().all(|b| b.is_ascii_graphic());
    if clean { Ok(()) } else { Err(Error::Invalid("invalid Docker API path".into())) }
}

fn unanswered(error: hyper::Error) -> Error {
    Error::Command(format!("Docker did not answer: {error}"))
}

impl Docker {
    pub fn forget(&self, target: &str) {
        self.access.lock().unwrap_or_else(|e| e.into_inner()).remove(target);
        self.idle.lock().unwrap_or_else(|e| e.into_inner()).remove(target);
    }

    /// Closes all idle links. They may run as root, so none may outlive a lock.
    pub fn clear_idle(&self) {
        self.idle.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    fn take(&self, connection: &Arc<Connection>, target: &str) -> Option<Link> {
        let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
        let links = idle.get_mut(target)?;
        while let Some(Idle { link, since }) = links.pop() {
            let usable = Arc::ptr_eq(&link.connection, connection)
                && !link.sender.is_closed()
                && since.elapsed() < KEEP_IDLE;
            if usable {
                return Some(link);
            }
        }
        None
    }

    /// Keeps a link whose reply has been read completely.
    async fn park(&self, target: &str, mut link: Link) {
        let ready = tokio::time::timeout(Duration::from_secs(1), link.sender.ready()).await;
        if !matches!(ready, Ok(Ok(()))) {
            return;
        }
        {
            let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
            let links = idle.entry(target.to_owned()).or_default();
            if links.len() >= MAX_IDLE {
                return;
            }
            links.push(Idle { link, since: Instant::now() });
        }
        let idle = Arc::downgrade(&self.idle);
        let target = target.to_owned();
        tokio::spawn(async move {
            tokio::time::sleep(KEEP_IDLE).await;
            let Some(idle) = idle.upgrade() else { return };
            let mut idle = idle.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(links) = idle.get_mut(&target) {
                links.retain(|i| i.since.elapsed() < KEEP_IDLE && !i.link.sender.is_closed());
                if links.is_empty() {
                    idle.remove(&target);
                }
            }
        });
    }

    async fn dial(
        &self,
        connection: &Connection,
        sudo: &Sudo,
        target: &str,
    ) -> Result<Box<dyn Stream>> {
        let known = self.access.lock().unwrap_or_else(|e| e.into_inner()).get(target).copied();
        let access = match known {
            Some(access) => access,
            None => {
                let access = probe(connection, sudo, target).await?;
                self.access.lock().unwrap_or_else(|e| e.into_inner()).insert(target.into(), access);
                access
            }
        };
        open(connection, sudo, target, access).await
    }

    async fn link(&self, connection: &Arc<Connection>, sudo: &Sudo, target: &str) -> Result<Link> {
        let stream = self.dial(connection, sudo, target).await?;
        let (sender, http) =
            hyper::client::conn::http1::handshake(TokioIo::new(stream)).await.map_err(unanswered)?;
        // A timeout can occur before response headers arrive. Drop the HTTP
        // driver then too, rather than leaving a detached SSH channel.
        let mut driver = tokio::task::JoinSet::new();
        driver.spawn(async move {
            let _ = http.await;
        });
        Ok(Link { sender, _driver: driver, connection: connection.clone() })
    }

    async fn send(
        &self,
        connection: &Arc<Connection>,
        sudo: &Sudo,
        target: &str,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(Response<Incoming>, Link)> {
        check_path(path)?;
        let payload = Bytes::from(body.map(serde_json::to_vec).transpose()?.unwrap_or_default());
        let request = || {
            Request::builder()
                .method(method.clone())
                .uri(path)
                .header("Host", "docker")
                .header("Content-Type", "application/json")
                .body(Full::new(payload.clone()))
                .map_err(|e| Error::Invalid(e.to_string()))
        };
        let mut reply = None;
        if let Some(mut link) = self.take(connection, target) {
            match link.sender.send_request(request()?).await {
                Ok(response) => reply = Some((response, link)),
                // The daemon closed the idle link. Repeat only what certainly
                // had no effect: reads, and requests that were never sent.
                Err(e) if method == Method::GET || e.is_canceled() => {}
                Err(e) => return Err(unanswered(e)),
            }
        }
        let (response, link) = match reply {
            Some(reply) => reply,
            None => {
                let mut link = self.link(connection, sudo, target).await?;
                match link.sender.send_request(request()?).await {
                    Ok(response) => (response, link),
                    Err(e) => {
                        // The daemon or the permissions may have changed.
                        self.forget(target);
                        return Err(diagnose(connection, sudo, target, e).await);
                    }
                }
            }
        };
        if response.status().is_client_error() || response.status().is_server_error() {
            let status = response.status();
            let bytes = http_body_util::Limited::new(response.into_body(), 128 * 1024)
                .collect().await.map_err(|e| Error::Command(e.to_string()))?.to_bytes();
            self.park(target, link).await;
            let message = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|v| v["message"].as_str().map(str::to_owned))
                .unwrap_or_else(|| status.to_string());
            return Err(Error::Command(message));
        }
        Ok((response, link))
    }

    /// Makes one API call and returns the JSON reply, or `null` if it is empty.
    pub async fn call(
        &self,
        connection: &Arc<Connection>,
        sudo: &Sudo,
        target: &str,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value> {
        // Registry metadata is opt-in, read-only and never receives an auth header.
        if path.starts_with("/distribution/") {
            if method != Method::GET || body.is_some() || !distribution_path(path) {
                return Err(Error::Invalid("invalid distribution request".into()));
            }
            return tokio::time::timeout(std::time::Duration::from_secs(20), async {
                let (response, _link) = self.send(connection, sudo, target, Method::GET, path, None).await?;
                let bytes = http_body_util::Limited::new(response.into_body(), 256 * 1024)
                    .collect().await.map_err(|e| Error::Command(e.to_string()))?.to_bytes();
                distribution_digest(&bytes)
            }).await.map_err(|_| Error::Timeout)?;
        }
        let (response, link) = self.send(connection, sudo, target, method, path, body).await?;
        let bytes = http_body_util::Limited::new(response.into_body(), 64 * 1024 * 1024)
            .collect()
            .await
            .map_err(|e| Error::Command(e.to_string()))?
            .to_bytes();
        self.park(target, link).await;
        if bytes.is_empty() { Ok(Value::Null) } else { Ok(serde_json::from_slice(&bytes)?) }
    }

    /// Follows a streaming reply such as logs, events or pull progress.
    #[allow(clippy::too_many_arguments)]
    pub async fn stream(
        &self,
        connection: &Arc<Connection>,
        sudo: &Sudo,
        target: &str,
        method: Method,
        path: &str,
        demultiplex: bool,
        cancel: CancellationToken,
        output: impl Fn(Vec<u8>) -> bool + Send,
    ) -> Result<()> {
        let (response, link) = self.send(connection, sudo, target, method, path, None).await?;
        let mut body = Guarded { body: response.into_body(), _link: link };
        let mut frames = Frames::default();
        loop {
            let frame = tokio::select! {
                frame = body.frame() => frame,
                () = cancel.cancelled() => return Ok(()),
            };
            let Some(frame) = frame else { return Ok(()) };
            let frame = frame.map_err(|e| Error::Command(e.to_string()))?;
            let Ok(data) = frame.into_data() else { continue };
            let data = if demultiplex { frames.push(&data) } else { data.to_vec() };
            if !data.is_empty() && !output(data) {
                return Ok(());
            }
        }
    }
}

async fn open(
    connection: &Connection,
    sudo: &Sudo,
    target: &str,
    access: Access,
) -> Result<Box<dyn Stream>> {
    if access == Access::Socket {
        return Ok(Box::new(connection.open_socket(SOCKET).await?.into_stream()));
    }
    let password = match access {
        Access::SudoPassword => Some(sudo.password(connection, target).await?),
        _ => None,
    };
    let channel = connection.open_session().await?;
    let dial = shell("exec docker system dial-stdio");
    let command = match access {
        Access::Command | Access::Socket => dial,
        Access::Sudo => format!("sudo -n {dial}"),
        Access::SudoPassword => format!("sudo -k -S -p '' {dial}"),
    };
    channel.exec(true, command).await?;
    let mut stream = channel.into_stream();
    if let Some(password) = password {
        stream.write_all(password.as_bytes()).await?;
        stream.write_all(b"\n").await?;
    }
    Ok(Box::new(stream))
}

/// Sends a ping. Returns false if this route does not lead to a daemon.
async fn ping(mut stream: Box<dyn Stream>) -> bool {
    let attempt = async {
        stream.write_all(b"GET /_ping HTTP/1.1\r\nHost: docker\r\nConnection: close\r\n\r\n").await.ok()?;
        let mut head = [0u8; 12];
        stream.read_exact(&mut head).await.ok()?;
        (&head == b"HTTP/1.1 200").then_some(())
    };
    let limit = std::time::Duration::from_secs(10);
    matches!(tokio::time::timeout(limit, attempt).await, Ok(Some(())))
}

/// Finds out how to reach the daemon. All questions are asked at once, since on
/// a distant server each one takes longer than answering it.
async fn probe(connection: &Connection, sudo: &Sudo, target: &str) -> Result<Access> {
    let socket = async {
        match open(connection, sudo, target, Access::Socket).await {
            Ok(stream) => ping(stream).await,
            Err(_) => false,
        }
    };
    // Some systems hide the program itself from normal users, so its socket or
    // its package counts as a sign too.
    let script = shell(
        "if docker version >/dev/null 2>&1; then echo direct; \
         elif command -v docker >/dev/null || [ -e /var/run/docker.sock ] \
         || [ -e /var/packages/ContainerManager ] || [ -e /var/packages/Docker ]; then echo present; fi",
    );
    let (socket, command, root) =
        tokio::join!(socket, connection.exec(&script), ops::root(connection));
    if socket {
        return Ok(Access::Socket);
    }
    match command?.stdout.trim_ascii() {
        b"direct" => return Ok(Access::Command),
        b"present" => {}
        _ => return Err(Error::Unsupported("Docker")),
    }
    match root? {
        Root::Already => Err(Error::Command("the Docker daemon is not running".into())),
        Root::Never => Err(Error::Denied),
        Root::Free => Ok(Access::Sudo),
        Root::Password => {
            sudo.password(connection, target).await?;
            Ok(Access::SudoPassword)
        }
    }
}

/// Explains why a new link got no answer.
async fn diagnose(connection: &Connection, sudo: &Sudo, target: &str, error: hyper::Error) -> Error {
    let check = "command -v docker >/dev/null || { echo missing; exit; }; \
                 docker version >/dev/null 2>&1 || echo stopped";
    match run(connection, sudo, target, check, b"").await {
        Ok(output) if output.stdout.trim_ascii() == b"missing" => Error::Unsupported("Docker"),
        Ok(output) if output.stdout.trim_ascii() == b"stopped" => {
            Error::Command("the Docker daemon is not running".into())
        }
        _ => unanswered(error),
    }
}

/// Strips the 8-byte headers Docker puts before stdout and stderr chunks of
/// containers without a TTY. Headers may be split across network packets.
#[derive(Default)]
struct Frames {
    header: Vec<u8>,
    remaining: usize,
}

impl Frames {
    fn push(&mut self, mut data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len());
        while !data.is_empty() {
            if self.remaining == 0 {
                let take = (8 - self.header.len()).min(data.len());
                self.header.extend_from_slice(&data[..take]);
                data = &data[take..];
                if self.header.len() == 8 {
                    let size: [u8; 4] = self.header[4..].try_into().expect("four bytes");
                    self.remaining = u32::from_be_bytes(size) as usize;
                    self.header.clear();
                }
            } else {
                let take = self.remaining.min(data.len());
                out.extend_from_slice(&data[..take]);
                self.remaining -= take;
                data = &data[take..];
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_survive_any_split() {
        let mut raw = vec![];
        for (kind, text) in [(1u8, "hello "), (2, ""), (1, "world\n")] {
            raw.extend_from_slice(&[kind, 0, 0, 0]);
            raw.extend_from_slice(&(text.len() as u32).to_be_bytes());
            raw.extend_from_slice(text.as_bytes());
        }
        for size in 1..raw.len() {
            let mut frames = Frames::default();
            let out: Vec<u8> = raw.chunks(size).flat_map(|c| frames.push(c)).collect();
            assert_eq!(out, b"hello world\n", "split by {size}");
        }
    }

    #[test]
    fn only_container_ids_reach_the_shell() {
        assert!(enter_script("c67fcf6d5b7a").is_ok());
        for bad in ["", "web;reboot", "$(id)", "-it"] {
            assert!(enter_script(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn only_valid_descriptor_digests_reach_the_registry_comparison() {
        let hash = format!("sha256:{}", "a".repeat(64));
        let reply = serde_json::json!({"Descriptor": {"digest": hash}, "Platforms": []});
        assert_eq!(distribution_digest(&serde_json::to_vec(&reply).unwrap()).unwrap(), hash);
        for reply in [serde_json::json!({"Id": hash}), serde_json::json!({"Descriptor":{"digest":"invalid"}})] {
            assert!(distribution_digest(&serde_json::to_vec(&reply).unwrap()).unwrap().is_null());
        }
    }

    #[test]
    fn registry_metadata_paths_cannot_select_other_resources() {
        assert!(distribution_path("/distribution/docker.io/library/nginx:latest/json"));
        assert!(distribution_path("/distribution/nas:5000/team/web:V1/json"));
        for bad in ["host/../a:b", "host/foo%2Fbar:b", "host/a:b?x=1", "host/a@sha256:abcd", "host:0/a:b", "host//a:b", "https://host/a:b"] {
            assert!(!distribution_path(&format!("/distribution/{bad}/json")));
        }
    }

    #[test]
    fn api_paths_cannot_smuggle_headers() {
        assert!(check_path("/containers/json?all=1").is_ok());
        for bad in ["containers", "/a b", "/a\r\nHost: x", "/é"] {
            assert!(check_path(bad).is_err(), "{bad:?}");
        }
    }
}
