//! Questions the backend asks the user while connecting.

use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type Answers = Option<Vec<String>>;

#[derive(Debug, Clone, Serialize)]
pub struct Field {
    pub label: String,
    pub echo: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Question {
    HostKey {
        address: String,
        port: u16,
        algorithm: String,
        fingerprint: String,
        /// Fingerprints trusted before. Non-empty means the key has changed.
        previous: Vec<String>,
    },
    /// A proxy command that did not come from this device.
    Command { host: String, command: String },
    Password { host: String, username: String, retry: bool },
    Passphrase { host: String, retry: bool },
    Keyboard { host: String, name: String, instructions: String, fields: Vec<Field> },
}

pub trait Prompter: Send + Sync {
    /// Resolves to `None` when the user cancels.
    fn ask(&self, question: Question) -> BoxFuture<'_, Answers>;
}

#[derive(Default)]
pub struct Pending(Mutex<HashMap<String, oneshot::Sender<Answers>>>);

impl Pending {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, oneshot::Sender<Answers>>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn answer(&self, id: &str, answers: Answers) {
        if let Some(sender) = self.lock().remove(id) {
            let _ = sender.send(answers);
        }
    }
}

/// Withdraws the dialog if the connection attempt is dropped.
struct Withdraw<'a>(&'a WindowPrompter, String);

impl Drop for Withdraw<'_> {
    fn drop(&mut self) {
        if self.0.pending.lock().remove(&self.1).is_some() {
            let _ = self.0.app.emit("ssh:prompt-withdrawn", &self.1);
        }
    }
}

pub struct WindowPrompter {
    pub app: AppHandle,
    pub pending: Arc<Pending>,
}

#[derive(Clone, Serialize)]
struct Envelope {
    id: String,
    question: Question,
}

impl Prompter for WindowPrompter {
    fn ask(&self, question: Question) -> BoxFuture<'_, Answers> {
        Box::pin(async move {
            let id = uuid::Uuid::new_v4().to_string();
            let (sender, receiver) = oneshot::channel();
            self.pending.lock().insert(id.clone(), sender);
            let _withdraw = Withdraw(self, id.clone());
            self.app.emit("ssh:prompt", Envelope { id, question }).ok()?;
            receiver.await.ok().flatten()
        })
    }
}
