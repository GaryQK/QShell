//! Dials TCP connections directly or through SOCKS5, SOCKS4a and HTTP proxies.
//!
//! Host names are always sent to the proxy unresolved so DNS does not leak.

use std::{net::Ipv6Addr, time::Duration};
#[cfg(desktop)]
use std::{
    pin::Pin,
    process::Stdio,
    task::{Context, Poll},
};

use base64::{prelude::BASE64_STANDARD, Engine};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

use crate::{
    error::{Error, Result},
    proxies::ProxyKind,
};

const DIAL_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub struct ProxyEndpoint {
    pub kind: ProxyKind,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    /// A command must be approved on this device before it may run.
    pub approved: bool,
}

fn failed(message: impl Into<String>) -> Error {
    Error::Proxy(message.into())
}

fn bare(address: &str) -> &str {
    address.trim_start_matches('[').trim_end_matches(']')
}

pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// Opens a connection to `host`, through the proxy if there is one.
pub async fn dial(
    proxy: Option<&ProxyEndpoint>,
    host: &str,
    port: u16,
) -> Result<Box<dyn Stream>> {
    match proxy {
        Some(proxy) if proxy.kind == ProxyKind::Command => {
            if !proxy.approved {
                return Err(Error::CommandNotApproved);
            }
            Ok(Box::new(run_command(&proxy.address, bare(host), port)?))
        }
        _ => Ok(Box::new(dial_tcp(proxy, host, port).await?)),
    }
}

#[cfg(mobile)]
fn run_command(_: &str, _: &str, _: u16) -> Result<TcpStream> {
    Err(failed("proxy commands do not work on mobile devices"))
}

/// The process ends with the connection.
#[cfg(desktop)]
struct CommandStream {
    _child: tokio::process::Child,
    stdin: tokio::process::ChildStdin,
    stdout: tokio::process::ChildStdout,
}

/// Fills in %h, %p and %%. The host may come from an imported file, so only
/// characters that mean nothing to a shell are let through.
#[cfg(desktop)]
fn expand(command: &str, host: &str, port: u16) -> Result<String> {
    let plain = |c: char| c.is_alphanumeric() || ".-_:%".contains(c);
    if host.starts_with('-') || !host.chars().all(plain) {
        return Err(failed("this host name cannot be used in a proxy command"));
    }
    let mut out = String::with_capacity(command.len() + host.len());
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match (c, if c == '%' { chars.clone().next() } else { None }) {
            ('%', Some('h')) => out.push_str(host),
            ('%', Some('p')) => out.push_str(&port.to_string()),
            ('%', Some('%')) => out.push('%'),
            (c, _) => {
                out.push(c);
                continue;
            }
        }
        chars.next();
    }
    Ok(out)
}

#[cfg(desktop)]
fn run_command(command: &str, host: &str, port: u16) -> Result<CommandStream> {
    let line = expand(command, host, port)?;
    #[cfg(windows)]
    let mut process = {
        let mut process = tokio::process::Command::new("cmd");
        // raw_arg keeps the user's own quoting; the flag hides the console.
        process.raw_arg("/D /S /C ").raw_arg(format!("\"{line}\"")).creation_flags(0x0800_0000);
        process
    };
    #[cfg(unix)]
    let mut process = {
        let mut process = tokio::process::Command::new("sh");
        process.arg("-c").arg(format!("exec {line}"));
        process
    };
    let mut child = process
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| failed(format!("cannot start the proxy command: {e}")))?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(failed("cannot start the proxy command"));
    };
    Ok(CommandStream { _child: child, stdin, stdout })
}

#[cfg(desktop)]
impl AsyncRead for CommandStream {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut tokio::io::ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdout).poll_read(cx, buf)
    }
}

#[cfg(desktop)]
impl AsyncWrite for CommandStream {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.stdin).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdin).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdin).poll_shutdown(cx)
    }
}

async fn dial_tcp(proxy: Option<&ProxyEndpoint>, host: &str, port: u16) -> Result<TcpStream> {
    timeout(DIAL_TIMEOUT, async {
        let host = bare(host);
        let Some(proxy) = proxy else {
            let stream = TcpStream::connect((host, port)).await?;
            stream.set_nodelay(true)?;
            return Ok(stream);
        };
        let mut stream = TcpStream::connect((bare(&proxy.address), proxy.port))
            .await
            .map_err(|e| failed(format!("cannot reach the proxy: {e}")))?;
        stream.set_nodelay(true)?;
        match proxy.kind {
            ProxyKind::Socks5 => socks5(&mut stream, proxy, host, port).await,
            ProxyKind::Socks4a => socks4a(&mut stream, proxy, host, port).await,
            ProxyKind::Http => http(&mut stream, proxy, host, port).await,
            ProxyKind::Command => Err(failed("unexpected proxy type")),
        }
        .map_err(|e| match e {
            Error::Io(e) => failed(format!("the proxy closed the connection: {e}")),
            other => other,
        })?;
        Ok(stream)
    })
    .await
    .map_err(|_| Error::Timeout)?
}

fn short(value: &str) -> Result<u8> {
    u8::try_from(value.len()).map_err(|_| failed("a proxy field is longer than 255 bytes"))
}

async fn socks5(s: &mut TcpStream, proxy: &ProxyEndpoint, host: &str, port: u16) -> Result<()> {
    let greeting: &[u8] = if proxy.username.is_empty() { &[5, 1, 0] } else { &[5, 2, 0, 2] };
    s.write_all(greeting).await?;
    let mut reply = [0u8; 2];
    s.read_exact(&mut reply).await?;
    match reply {
        [5, 0] => {}
        [5, 2] if !proxy.username.is_empty() => {
            let mut auth = vec![1, short(&proxy.username)?];
            auth.extend_from_slice(proxy.username.as_bytes());
            auth.push(short(&proxy.password)?);
            auth.extend_from_slice(proxy.password.as_bytes());
            s.write_all(&auth).await?;
            s.read_exact(&mut reply).await?;
            if reply[1] != 0 {
                return Err(failed("the proxy rejected the user name or password"));
            }
        }
        [5, _] => return Err(failed("the proxy requires different authentication")),
        _ => return Err(failed("the server is not a SOCKS5 proxy")),
    }

    let mut request = vec![5, 1, 0];
    match host.parse() {
        Ok(std::net::IpAddr::V4(ip)) => {
            request.push(1);
            request.extend_from_slice(&ip.octets());
        }
        Ok(std::net::IpAddr::V6(ip)) => {
            request.push(4);
            request.extend_from_slice(&ip.octets());
        }
        Err(_) => {
            request.extend_from_slice(&[3, short(host)?]);
            request.extend_from_slice(host.as_bytes());
        }
    }
    request.extend_from_slice(&port.to_be_bytes());
    s.write_all(&request).await?;

    let mut head = [0u8; 4];
    s.read_exact(&mut head).await?;
    if head[1] != 0 {
        return Err(failed(match head[1] {
            2 => "the proxy rules do not allow this connection",
            3 => "the proxy reports the network is unreachable",
            4 => "the proxy reports the host is unreachable",
            5 => "the proxy reports the connection was refused",
            _ => "the proxy could not connect to the host",
        }));
    }
    let bound = match head[3] {
        1 => 4,
        4 => 16,
        3 => s.read_u8().await? as usize,
        _ => return Err(failed("the proxy sent an invalid reply")),
    };
    s.read_exact(&mut vec![0u8; bound + 2]).await?;
    Ok(())
}

async fn socks4a(s: &mut TcpStream, proxy: &ProxyEndpoint, host: &str, port: u16) -> Result<()> {
    if host.parse::<Ipv6Addr>().is_ok() {
        return Err(failed("SOCKS4a does not support IPv6 addresses"));
    }
    if host.contains('\0') || proxy.username.contains('\0') {
        return Err(failed("invalid proxy field"));
    }
    let mut request = vec![4, 1];
    request.extend_from_slice(&port.to_be_bytes());
    match host.parse::<std::net::Ipv4Addr>() {
        Ok(ip) => {
            request.extend_from_slice(&ip.octets());
            request.extend_from_slice(proxy.username.as_bytes());
            request.push(0);
        }
        Err(_) => {
            request.extend_from_slice(&[0, 0, 0, 1]);
            request.extend_from_slice(proxy.username.as_bytes());
            request.push(0);
            request.extend_from_slice(host.as_bytes());
            request.push(0);
        }
    }
    s.write_all(&request).await?;
    let mut reply = [0u8; 8];
    s.read_exact(&mut reply).await?;
    match reply[1] {
        0x5a => Ok(()),
        0x5c | 0x5d => Err(failed("the proxy rejected the user name")),
        _ => Err(failed("the proxy could not connect to the host")),
    }
}

async fn http(s: &mut TcpStream, proxy: &ProxyEndpoint, host: &str, port: u16) -> Result<()> {
    if host.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(failed("invalid host name"));
    }
    let authority =
        if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
    let mut request = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n");
    if !proxy.username.is_empty() {
        let token = BASE64_STANDARD.encode(format!("{}:{}", proxy.username, proxy.password));
        request.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    request.push_str("\r\n");
    s.write_all(request.as_bytes()).await?;

    // Read byte by byte: anything after the blank line already belongs to SSH.
    let mut head = Vec::with_capacity(256);
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 * 1024 {
            return Err(failed("the proxy sent an oversized reply"));
        }
        head.push(s.read_u8().await?);
    }
    let head = String::from_utf8_lossy(&head);
    match head.split_whitespace().nth(1) {
        Some(code) if code.starts_with('2') => Ok(()),
        Some("407") => Err(failed("the proxy rejected the user name or password")),
        Some(code) => Err(failed(format!("the proxy answered with status {code}"))),
        None => Err(failed("the server is not an HTTP proxy")),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn proxy_commands_expand_safely() {
        let expand = |c: &str, h: &str| super::expand(c, h, 22);
        assert_eq!(expand("nc -X 5 %h %p 100%%", "a.b").unwrap(), "nc -X 5 a.b 22 100%");
        assert_eq!(expand("x %z %", "::1").unwrap(), "x %z %");
        for bad in ["a;reboot", "$(id)", "a b", "-oProxyCommand=x", "a&b", "a|b"] {
            assert!(expand("nc %h", bad).is_err(), "{bad}");
        }
    }
}
