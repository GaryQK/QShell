//! Interactive shells.
//!
//! Reading and writing run as separate tasks. In a single loop, a large paste
//! could block on the send window while the server waits for us to read its
//! echo, and neither side would make progress.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicIsize, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::Duration,
};

use russh::ChannelMsg;
use serde::Serialize;
use tokio::{
    sync::{mpsc, Notify},
    time::{timeout_at, Instant},
};

use zeroize::Zeroizing;

use super::client::Connection;
use crate::error::{Error, Result};

/// Stop reading from the server once the UI is this far behind.
const HIGH_WATER: isize = 1024 * 1024;
const MAX_BATCH: usize = 64 * 1024;
const BATCH_WINDOW: Duration = Duration::from_millis(4);

pub enum Input {
    Data(Vec<u8>),
    Resize(u32, u32),
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exit {
    pub code: Option<u32>,
    /// The connection dropped, as opposed to the shell ending normally.
    pub lost: bool,
}

#[derive(Default)]
struct Flow {
    unacked: AtomicIsize,
    acked: Notify,
    closed: tokio_util::sync::CancellationToken,
}

impl Flow {
    async fn wait_for_room(&self) {
        while self.unacked.load(Ordering::Acquire) > HIGH_WATER {
            self.acked.notified().await;
        }
    }

    fn ack(&self, bytes: usize) {
        self.unacked.fetch_sub(bytes as isize, Ordering::AcqRel);
        self.acked.notify_one();
    }
}

struct Entry {
    input: mpsc::UnboundedSender<Input>,
    flow: Arc<Flow>,
}

#[derive(Default)]
pub struct Terminals(Mutex<HashMap<String, Entry>>);

pub struct Reservation {
    id: String,
    terminals: Arc<Terminals>,
    input: mpsc::UnboundedReceiver<Input>,
    flow: Arc<Flow>,
    size: (u32, u32),
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.terminals.lock().remove(&self.id);
    }
}

impl Terminals {
    #[cfg(desktop)]
    pub fn is_active(&self) -> bool {
        !self.lock().is_empty()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Entry>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Registers the terminal before connecting, so it can be closed or
    /// resized while the connection is still being set up.
    pub fn reserve(self: &Arc<Self>, id: String, cols: u32, rows: u32) -> Result<Reservation> {
        let (sender, input) = mpsc::unbounded_channel();
        let flow = Arc::new(Flow::default());
        let mut map = self.lock();
        if map.contains_key(&id) {
            return Err(Error::Invalid("this terminal is already open".into()));
        }
        map.insert(id.clone(), Entry { input: sender, flow: flow.clone() });
        Ok(Reservation { id, terminals: self.clone(), input, flow, size: (cols, rows) })
    }

    pub fn send(&self, id: &str, input: Input) -> Result<()> {
        let map = self.lock();
        let entry = map.get(id).ok_or(Error::NotFound("terminal"))?;
        // Closing cannot depend on an ACK from an already disposed webview.
        if matches!(input, Input::Close) { entry.flow.closed.cancel(); }
        entry.input.send(input).map_err(|_| Error::NotFound("terminal"))
    }

    pub fn ack(&self, id: &str, bytes: usize) {
        if let Some(entry) = self.lock().get(id) {
            entry.flow.ack(bytes);
        }
    }
}

impl Reservation {
    /// Runs `work`, giving up as soon as the user closes the terminal.
    pub async fn during<T>(&mut self, work: impl std::future::Future<Output = Result<T>>) -> Result<T> {
        tokio::pin!(work);
        loop {
            tokio::select! {
                biased;
                () = self.flow.closed.cancelled() => return Err(Error::Cancelled),
                result = &mut work => return result,
                input = self.input.recv() => match input {
                    Some(Input::Resize(cols, rows)) => self.size = (cols, rows),
                    Some(Input::Data(_)) => {}
                    Some(Input::Close) | None => return Err(Error::Cancelled),
                },
            }
        }
    }

    pub async fn start(
        mut self,
        connection: Arc<Connection>,
        mut channel: russh::Channel<russh::client::Msg>,
        command: Option<(String, Option<Zeroizing<String>>)>,
        output: impl Fn(Vec<u8>) -> bool + Send + 'static,
        on_exit: impl FnOnce(Exit) + Send + 'static,
    ) -> Result<()> {
        let (cols, rows) = self.size;
        // The user can cancel while the PTY or container prompt is opening.
        let early = self.during(async {
            channel.request_pty(true, "xterm-256color", cols, rows, 0, 0, &[]).await?;
            match command {
                Some((command, password)) => {
                    channel.exec(true, command).await?;
                    if let Some(password) = password {
                        return send_password(&mut channel, &password).await;
                    }
                }
                None => channel.request_shell(true).await?,
            }
            Ok(Vec::new())
        }).await?;
        let (mut reader, writer) = channel.split();
        let mut this = self;
        let (_unused, placeholder) = mpsc::unbounded_channel();
        let mut input = std::mem::replace(&mut this.input, placeholder);

        let closed = this.flow.closed.clone();
        let write_task = tokio::spawn(async move {
            let forward = async {
                while let Some(message) = input.recv().await {
                    let sent = match message {
                        Input::Data(data) => writer.data_bytes(data).await,
                        Input::Resize(cols, rows) => writer.window_change(cols, rows, 0, 0).await,
                        Input::Close => break,
                    };
                    if sent.is_err() { break; }
                }
            };
            tokio::select! {
                biased;
                () = closed.cancelled() => (),
                () = forward => (),
            }
            let _ = tokio::time::timeout(Duration::from_secs(2), writer.close()).await;
        });

        tokio::spawn(async move {
            let mut code = None;
            let mut open = early.is_empty() || {
                this.flow.unacked.fetch_add(early.len() as isize, Ordering::AcqRel);
                output(early)
            };
            while open {
                let first = tokio::select! {
                    biased;
                    () = this.flow.closed.cancelled() => break,
                    message = async { this.flow.wait_for_room().await; reader.wait().await } => message,
                };
                let Some(first) = first else { break };
                let mut batch = Vec::new();
                open = absorb(first, &mut batch, &mut code);
                let deadline = Instant::now() + BATCH_WINDOW;
                while open && !batch.is_empty() && batch.len() < MAX_BATCH {
                    match timeout_at(deadline, reader.wait()).await {
                        Ok(Some(message)) => open = absorb(message, &mut batch, &mut code),
                        Ok(None) => open = false,
                        Err(_) => break,
                    }
                }
                if !batch.is_empty() {
                    this.flow.unacked.fetch_add(batch.len() as isize, Ordering::AcqRel);
                    if !output(batch) {
                        break; // The window is gone.
                    }
                }
            }
            let cancelled = this.flow.closed.is_cancelled();
            let lost = !cancelled && code.is_none() && connection.is_closed();
            // On explicit cancellation, let the writer send channel-close.
            if !cancelled { write_task.abort(); }
            drop(this);
            on_exit(Exit { code, lost });
        });
        Ok(())
    }
}

/// Sending input before sudo prompts can lose it when the tty is flushed.
/// Wait for the elevated shell before letting user input follow the password.
async fn send_password(
    channel: &mut russh::Channel<russh::client::Msg>,
    password: &str,
) -> Result<Vec<u8>> {
    let prompt = crate::docker::SUDO_PROMPT.as_bytes();
    let ready = crate::docker::READY.as_bytes();
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut seen = Vec::new();
    let mut sent = false;
    loop {
        if let Some(at) = seen.windows(ready.len()).position(|w| w == ready) {
            return Ok(seen.split_off(at + ready.len()));
        }
        if seen.windows(prompt.len()).any(|w| w == prompt) {
            if sent {
                return Err(Error::WrongPassword);
            }
            let line = Zeroizing::new(format!("{password}\n"));
            channel.data(line.as_bytes()).await?;
            sent = true;
            seen.clear();
        }
        // Ignore banners but keep a possible marker split across SSH packets.
        let keep = prompt.len().max(ready.len()) - 1;
        seen.drain(..seen.len().saturating_sub(keep));
        match timeout_at(deadline, channel.wait()).await.map_err(|_| Error::Timeout)? {
            Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                seen.extend_from_slice(&data);
            }
            Some(ChannelMsg::Close) | None => return Err(Error::Dropped),
            Some(_) => {}
        }
    }
}

/// Returns false once the channel is finished.
fn absorb(message: ChannelMsg, batch: &mut Vec<u8>, code: &mut Option<u32>) -> bool {
    match message {
        ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
            batch.extend_from_slice(&data);
        }
        ChannelMsg::ExitStatus { exit_status } => *code = Some(exit_status),
        ChannelMsg::Close => return false,
        _ => {}
    }
    true
}
