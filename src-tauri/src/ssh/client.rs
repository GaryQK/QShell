use std::{
    borrow::Cow,
    sync::Arc,
    time::Duration,
};

use russh::{
    client::{self, AuthResult, Handle, KeyboardInteractiveAuthResponse},
    keys::{
        agent::client::{AgentClient, AgentStream},
        decode_secret_key, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate,
    },
    Channel, ChannelMsg, MethodKind, MethodSet,
};
use tokio::{
    sync::{Mutex, Notify},
    time::timeout,
};
use zeroize::Zeroizing;

use super::{
    dial::{dial, ProxyEndpoint, Stream},
    forward::RemotePorts,
    known_hosts::{self, Verdict},
    prompt::{Field, Prompter, Question},
};
use crate::{
    db::Db,
    error::{Error, Result},
    hosts::{AuthKind, HostSecret},
};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_ATTEMPTS: usize = 3;
/// Far more than any command here prints. A hostile server could otherwise
/// fill the memory of this computer.
const MAX_OUTPUT: usize = 64 * 1024 * 1024;

/// One hop: everything needed to reach and log in to a server.
#[derive(Clone)]
pub struct Target {
    pub label: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub auth: AuthKind,
    pub secret: HostSecret,
}

/// Hops from the first server dialed to the final one. The proxy, if any,
/// carries the first hop.
#[derive(Clone)]
pub struct Route {
    pub proxy: Option<ProxyEndpoint>,
    pub hops: Vec<Target>,
}

pub struct ClientHandler {
    db: Arc<Db>,
    prompter: Arc<dyn Prompter>,
    address: String,
    port: u16,
    key_received: Arc<Notify>,
    fingerprint: Arc<std::sync::OnceLock<String>>,
    remote_ports: Arc<RemotePorts>,
}

impl client::Handler for ClientHandler {
    type Error = Error;

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: Channel<client::Msg>,
        _connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<()> {
        // Dropping `reply` refuses ports that were never requested.
        let Some((host, port)) = self.remote_ports.target(connected_port) else {
            return Ok(());
        };
        tokio::spawn(async move {
            match tokio::net::TcpStream::connect((host.trim_matches(['[', ']']), port)).await {
                Ok(mut stream) => {
                    reply.accept().await;
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut channel.into_stream()).await;
                }
                Err(_) => reply.reject(russh::ChannelOpenFailure::ConnectFailed).await,
            }
        });
        Ok(())
    }

    async fn check_server_key(&mut self, presented: &PublicKeyOrCertificate) -> Result<bool> {
        self.key_received.notify_one();
        let mut key = presented.public_key();
        key.set_comment("");
        self.fingerprint.get_or_init(|| key.fingerprint(HashAlg::Sha256).to_string());
        let encoded = key.to_openssh().map_err(|e| Error::Ssh(e.to_string()))?;
        let previous = match known_hosts::check(&self.db, &self.address, self.port, &encoded)? {
            Verdict::Trusted => return Ok(true),
            Verdict::Unknown => vec![],
            Verdict::Changed(previous) => previous,
        };
        let changed = !previous.is_empty();
        let algorithm = key.algorithm().to_string();
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        let answer = self
            .prompter
            .ask(Question::HostKey {
                address: self.address.clone(),
                port: self.port,
                algorithm: algorithm.clone(),
                fingerprint: fingerprint.clone(),
                previous,
            })
            .await;
        if answer.is_none_or(|a| a.first().map(String::as_str) != Some("trust")) {
            return Err(Error::HostKeyRejected);
        }
        known_hosts::trust(
            &self.db, &self.address, self.port, &algorithm, &encoded, &fingerprint,
        )?;
        let kind = if changed { "hostkey.replaced" } else { "hostkey.trusted" };
        self.db.audit(kind, &format!("{}:{}", self.address, self.port), &fingerprint)?;
        Ok(true)
    }
}

pub struct ExecOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub code: Option<u32>,
}

pub(crate) struct LoginPassword {
    pub value: Zeroizing<String>,
    /// The password passed the sudo probe, not a grant to run arbitrary commands.
    pub sudo_verified: bool,
}

/// The actual authenticated endpoint, not a possibly edited host library entry.
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Peer {
    pub address: String,
    pub port: u16,
    pub username: String,
    pub fingerprint: String,
}

/// A finding about the server that is trusted for a short while.
pub struct Recent<T>(Option<(std::time::Instant, T)>);

impl<T> Default for Recent<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: Copy> Recent<T> {
    const TRUST: Duration = Duration::from_secs(60);

    pub fn get(&self) -> Option<T> {
        self.0.filter(|(at, _)| at.elapsed() < Self::TRUST).map(|(_, value)| value)
    }

    pub fn set(&mut self, value: T) -> T {
        self.0 = Some((std::time::Instant::now(), value));
        value
    }

    pub fn clear(&mut self) {
        self.0 = None;
    }
}

/// Saves repeating the same questions before every privileged command. The
/// locks also let commands that start together share one answer.
#[derive(Default)]
pub struct Checks {
    pub root: Mutex<Recent<crate::ops::Root>>,
    pub docker_direct: Mutex<Recent<bool>>,
}

pub struct Connection {
    pub checks: Checks,
    pub peer: Peer,
    handle: Handle<ClientHandler>,
    pub remote_ports: Arc<RemotePorts>,
    /// The password this login was accepted with, to be offered to sudo on the
    /// same server. In memory only, and gone with the connection.
    pub(crate) login_password: Mutex<Option<LoginPassword>>,
    /// Keeps the jump host alive for as long as this connection uses it.
    _via: Option<Arc<Connection>>,
}

impl Connection {
    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    pub async fn open_session(&self) -> Result<Channel<client::Msg>> {
        Ok(self.handle.channel_open_session().await?)
    }

    /// Opens a TCP connection from the server.
    pub async fn open_tcp(&self, host: &str, port: u16) -> Result<Channel<client::Msg>> {
        let host = host.trim_matches(['[', ']']);
        self.handle.channel_open_direct_tcpip(host, port.into(), "127.0.0.1", 0).await
            .map_err(|error| match error {
                russh::Error::ChannelOpenFailure(russh::ChannelOpenFailure::AdministrativelyProhibited) => Error::ForwardDenied,
                other => other.into(),
            })
    }

    pub async fn listen_remote(&self, address: &str, port: u32) -> Result<()> {
        self.handle.tcpip_forward(address, port).await?;
        Ok(())
    }

    pub async fn stop_remote(&self, address: &str, port: u32) {
        let _ = self.handle.cancel_tcpip_forward(address, port).await;
    }

    /// Opens a Unix socket on the server.
    pub async fn open_socket(&self, path: &str) -> Result<Channel<client::Msg>> {
        Ok(self.handle.channel_open_direct_streamlocal(path).await?)
    }

    pub async fn exec(&self, command: &str) -> Result<ExecOutput> {
        self.exec_with(command, b"").await
    }

    /// Runs a command with `input` on stdin. Meant for small inputs: the
    /// output is only read once everything has been sent.
    pub async fn exec_with(&self, command: &str, input: &[u8]) -> Result<ExecOutput> {
        let mut channel = self.open_session().await?;
        channel.exec(true, command).await?;
        if !input.is_empty() {
            channel.data(input).await?;
        }
        channel.eof().await?;
        let mut output = ExecOutput { stdout: vec![], stderr: vec![], code: None };
        while let Some(message) = channel.wait().await {
            match message {
                ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }
                    if output.stdout.len() + output.stderr.len() + data.len() > MAX_OUTPUT =>
                {
                    let _ = channel.close().await;
                    return Err(Error::Ssh("the server sent too much output".into()));
                }
                ChannelMsg::Data { data } => output.stdout.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, .. } => output.stderr.extend_from_slice(&data),
                ChannelMsg::ExitStatus { exit_status } => output.code = Some(exit_status),
                ChannelMsg::Failure => {
                    return Err(Error::Ssh("the server refused to run the command".into()))
                }
                _ => {}
            }
        }
        Ok(output)
    }
}

pub async fn connect(
    db: Arc<Db>,
    prompter: Arc<dyn Prompter>,
    mut route: Route,
) -> Result<Arc<Connection>> {
    if let (Some(proxy), Some(hop)) = (&mut route.proxy, route.hops.first()) {
        if !proxy.approved {
            let question =
                Question::Command { host: hop.label.clone(), command: proxy.address.clone() };
            let answer = prompter.ask(question).await;
            if answer.is_none_or(|a| a.first().map(String::as_str) != Some("run")) {
                return Err(Error::Cancelled);
            }
            crate::proxies::approve(&db, &proxy.address)?;
            db.audit("proxy.command_approved", &hop.label, "")?;
            proxy.approved = true;
        }
    }
    let mut previous: Option<Arc<Connection>> = None;
    for hop in route.hops {
        let stream: Box<dyn Stream> = match &previous {
            None => dial(route.proxy.as_ref(), &hop.address, hop.port).await?,
            Some(via) => Box::new(
                timeout(
                    HANDSHAKE_TIMEOUT,
                    via.handle.channel_open_direct_tcpip(
                        hop.address.trim_matches(['[', ']']),
                        hop.port.into(),
                        "127.0.0.1",
                        0,
                    ),
                )
                .await
                .map_err(|_| Error::Timeout)?
                .map_err(|e| Error::Ssh(format!("the jump host could not connect: {e}")))?
                .into_stream(),
            ),
        };
        let remote_ports = Arc::new(RemotePorts::default());
        let (handle, password, fingerprint) =
            login(db.clone(), prompter.clone(), &hop, stream, remote_ports.clone()).await?;
        previous = Some(Arc::new(Connection {
            checks: Checks::default(),
            peer: Peer { address: hop.address, port: hop.port, username: hop.username, fingerprint },
            handle,
            remote_ports,
            login_password: Mutex::new(password.map(|value| LoginPassword { value, sudo_verified: false })),
            _via: previous,
        }));
    }
    previous.ok_or(Error::NotFound("host"))
}

async fn login(
    db: Arc<Db>,
    prompter: Arc<dyn Prompter>,
    hop: &Target,
    stream: Box<dyn Stream>,
    remote_ports: Arc<RemotePorts>,
) -> Result<(Handle<ClientHandler>, Option<Zeroizing<String>>, String)> {
    let mut config = client::Config::default();
    config.keepalive_interval = Some(Duration::from_secs(20));
    config.keepalive_max = 3;
    config.nodelay = true;
    // Ask for the key type we already trust, so a server that merely gained a
    // new one does not look like it changed.
    let trusted = known_hosts::algorithms(&db, &hop.address, hop.port)?;
    if !trusted.is_empty() {
        let mut keys = config.preferred.key.to_vec();
        // A trusted RSA key is stored as `ssh-rsa` but negotiated as rsa-sha2-*.
        keys.sort_by_key(|a| {
            let rsa = a.clone().is_rsa() && trusted.iter().any(|t| t == "ssh-rsa");
            !(rsa || trusted.contains(&a.to_string()))
        });
        config.preferred.key = Cow::Owned(keys);
    }

    let key_received = Arc::new(Notify::new());
    let fingerprint = Arc::new(std::sync::OnceLock::new());
    let handler = ClientHandler {
        fingerprint: fingerprint.clone(),
        db,
        prompter: prompter.clone(),
        address: hop.address.clone(),
        port: hop.port,
        key_received: key_received.clone(),
        remote_ports,
    };
    let handshake = client::connect_stream(Arc::new(config), stream, handler);
    tokio::pin!(handshake);
    // The deadline covers the server only, not the time the user spends
    // reading the fingerprint dialog.
    let early = timeout(HANDSHAKE_TIMEOUT, async {
        tokio::select! {
            result = &mut handshake => Some(result),
            () = key_received.notified() => None,
        }
    })
    .await
    .map_err(|_| Error::Timeout)?;
    let mut handle = match early {
        Some(result) => result?,
        None => handshake.await?,
    };
    let password = authenticate(&mut handle, hop, prompter.as_ref()).await?;
    Ok((handle, password, fingerprint.get().cloned().ok_or(Error::HostKeyRejected)?))
}

enum Step {
    Done,
    Next(MethodSet),
}

impl From<AuthResult> for Step {
    fn from(result: AuthResult) -> Self {
        match result {
            AuthResult::Success => Self::Done,
            AuthResult::Failure { remaining_methods, .. } => Self::Next(remaining_methods),
        }
    }
}

/// Follows the methods the server offers, so chained requirements such as
/// "key, then one-time code" work without special cases. Returns the password
/// that was used, if any.
async fn authenticate(
    handle: &mut Handle<ClientHandler>,
    hop: &Target,
    prompter: &dyn Prompter,
) -> Result<Option<Zeroizing<String>>> {
    let mut used = None;
    let mut key_pending = hop.auth == AuthKind::Key && hop.secret.private_key.is_some();
    let mut agent_pending = hop.auth == AuthKind::Agent;
    let mut stored_password = hop.secret.password.clone();
    let (mut passwords, mut rounds) = (0, 0);

    let mut step: Step = handle.authenticate_none(&hop.username).await?.into();
    loop {
        let methods = match step {
            Step::Done => return Ok(used),
            Step::Next(methods) => methods,
        };
        if handle.is_closed() {
            return Err(Error::AuthFailed);
        }
        step = if key_pending && methods.contains(&MethodKind::PublicKey) {
            key_pending = false;
            let key = load_key(hop, prompter).await?;
            let hash = if key.algorithm().is_rsa() {
                handle.best_supported_rsa_hash().await?.flatten().or(Some(HashAlg::Sha256))
            } else {
                None
            };
            let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
            handle.authenticate_publickey(&hop.username, key).await?.into()
        } else if agent_pending && methods.contains(&MethodKind::PublicKey) {
            agent_pending = false;
            try_agent(handle, hop, methods).await?
        } else if methods.contains(&MethodKind::Password) && passwords < MAX_ATTEMPTS {
            let password = match stored_password.take() {
                Some(password) => password,
                None => {
                    let question = Question::Password {
                        host: hop.label.clone(),
                        username: hop.username.clone(),
                        retry: passwords > 0,
                    };
                    let answers = prompter.ask(question).await.ok_or(Error::Cancelled)?;
                    answers.into_iter().next().unwrap_or_default()
                }
            };
            passwords += 1;
            let candidate = Zeroizing::new(password.clone());
            let result = handle.authenticate_password(&hop.username, password).await?;
            if matches!(result, AuthResult::Success | AuthResult::Failure { partial_success: true, .. }) {
                used = Some(candidate);
            }
            result.into()
        } else if methods.contains(&MethodKind::KeyboardInteractive) && rounds < MAX_ATTEMPTS {
            rounds += 1;
            keyboard_interactive(handle, hop, prompter, &mut stored_password, &mut used).await?
        } else {
            return Err(Error::AuthFailed);
        };
    }
}

fn is_encrypted(key: &str) -> bool {
    matches!(decode_secret_key(key, None), Err(russh::keys::Error::KeyIsEncrypted))
        || key.contains("ENCRYPTED")
        || key.lines().any(|l| {
            l.strip_prefix("Encryption:").is_some_and(|kind| kind.trim() != "none")
        })
}

async fn load_key(hop: &Target, prompter: &dyn Prompter) -> Result<PrivateKey> {
    let text = hop.secret.private_key.as_deref().unwrap_or_default();
    let error = match decode_secret_key(text, None) {
        Ok(key) => return Ok(key),
        Err(e) => e,
    };
    if !is_encrypted(text) {
        return Err(Error::InvalidKey(error.to_string()));
    }
    if let Some(passphrase) = hop.secret.passphrase.as_deref() {
        if let Ok(key) = decode_secret_key(text, Some(passphrase)) {
            return Ok(key);
        }
    }
    for attempt in 0..MAX_ATTEMPTS {
        let question = Question::Passphrase { host: hop.label.clone(), retry: attempt > 0 };
        let answers = prompter.ask(question).await.ok_or(Error::Cancelled)?;
        let passphrase = answers.into_iter().next().unwrap_or_default();
        if let Ok(key) = decode_secret_key(text, Some(&passphrase)) {
            return Ok(key);
        }
    }
    Err(Error::WrongPassword)
}

type Agent = AgentClient<Box<dyn AgentStream + Send + Unpin + 'static>>;

async fn connect_agent() -> Result<Agent> {
    #[cfg(windows)]
    {
        if let Ok(agent) = AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await {
            return Ok(agent.dynamic());
        }
        AgentClient::connect_pageant()
            .await
            .map(|a| a.dynamic())
            .map_err(|e| Error::Agent(e.to_string()))
    }
    #[cfg(unix)]
    {
        AgentClient::connect_env()
            .await
            .map(|a| a.dynamic())
            .map_err(|e| Error::Agent(e.to_string()))
    }
}

async fn try_agent(
    handle: &mut Handle<ClientHandler>,
    hop: &Target,
    mut methods: MethodSet,
) -> Result<Step> {
    let mut agent = connect_agent().await?;
    let identities =
        agent.request_identities().await.map_err(|e| Error::Agent(e.to_string()))?;
    let hash = handle.best_supported_rsa_hash().await?.flatten();
    for identity in identities {
        let key = identity.public_key().into_owned();
        let hash = if key.algorithm().is_rsa() { hash } else { None };
        let Ok(result) =
            handle.authenticate_publickey_with(&hop.username, key, hash, &mut agent).await
        else {
            continue; // The agent declined to sign with this key.
        };
        match result {
            AuthResult::Success => return Ok(Step::Done),
            AuthResult::Failure { remaining_methods, partial_success } => {
                methods = remaining_methods;
                if partial_success || !methods.contains(&MethodKind::PublicKey) {
                    break;
                }
            }
        }
    }
    Ok(Step::Next(methods))
}

/// Match the whole field label: a suffix match would also accept “One-time password”.
fn is_password_prompt(prompt: &str) -> bool {
    let label = prompt.trim().trim_end_matches([':', '：']).trim_end();
    // PAM can prefix the prompt with the account name.
    let label = match label.split_once(' ') {
        Some((account, field)) if account.starts_with('(') && account.ends_with(')') => field,
        Some((account, field)) if account.ends_with("'s") => field,
        _ => label,
    };
    label.eq_ignore_ascii_case("password") || matches!(label, "密码" | "密碼")
}

async fn keyboard_interactive(
    handle: &mut Handle<ClientHandler>,
    hop: &Target,
    prompter: &dyn Prompter,
    stored_password: &mut Option<String>,
    used: &mut Option<Zeroizing<String>>,
) -> Result<Step> {
    // Keep the password across subsequent challenges, but only promote it to
    // a sudo candidate after the server accepts this authentication factor.
    let mut candidate = None;
    let mut response =
        handle.authenticate_keyboard_interactive_start(&hop.username, None).await?;
    loop {
        let (name, instructions, prompts) = match response {
            KeyboardInteractiveAuthResponse::Success => {
                if candidate.is_some() {
                    *used = candidate;
                }
                return Ok(Step::Done);
            }
            KeyboardInteractiveAuthResponse::Failure { remaining_methods, partial_success } => {
                if partial_success && candidate.is_some() {
                    *used = candidate;
                }
                return Ok(Step::Next(remaining_methods));
            }
            KeyboardInteractiveAuthResponse::InfoRequest { name, instructions, prompts } => {
                (name, instructions, prompts)
            }
        };
        // Only fill in the saved password when the server clearly asks for it,
        // never for a one-time code.
        let asks_password = matches!(&prompts[..], [p] if !p.echo && is_password_prompt(&p.prompt));
        let answers = if prompts.is_empty() {
            vec![]
        } else if let Some(password) = stored_password.take_if(|_| asks_password) {
            vec![password]
        } else {
            let question = Question::Keyboard {
                host: hop.label.clone(),
                name,
                instructions,
                fields: prompts
                    .iter()
                    .map(|p| Field { label: p.prompt.clone(), echo: p.echo })
                    .collect(),
            };
            let mut answers = prompter.ask(question).await.ok_or(Error::Cancelled)?;
            answers.resize(prompts.len(), String::new());
            answers
        };
        if asks_password {
            candidate = answers.first().cloned().map(Zeroizing::new);
        }
        response = handle.authenticate_keyboard_interactive_respond(answers).await?;
    }
}

#[cfg(test)]
mod tests {
    use super::is_password_prompt;

    #[test]
    fn only_reuse_an_account_password() {
        for label in ["Password: ", "(admin@nas) Password:", "admin@nas's password:", "密码：", "密碼:"] {
            assert!(is_password_prompt(label));
        }
        for label in ["One-time password:", "One-time (OTP) Password:", "OTP:", "Verification code:", "动态密码：", "New password:"] {
            assert!(!is_password_prompt(label));
        }
    }
}
