use std::{path::PathBuf, sync::Arc, time::Instant};

use serde::Serialize;
use tauri::{
    ipc::{Channel, Response},
    AppHandle, Emitter, Manager, State,
};

use crate::{
    docker,
    error::{Error, Result},
    hosts::{self, AuthKind, Host, HostInput},
    ops::{self, monitor, Process, Schedules, Service, ServiceAction},
    proxies::{self, Proxy, ProxyInput},
    sftp::{
        transfer::{recovery, Policy, Direction, OnConflict, Report, Update},
        Listing, Remote, TextFile,
    },
    ssh::{
        self,
        dial::dial,
        forward::{self, Forward},
        known_hosts::{self, KnownHost},
        prompt::{Answers, Prompter, WindowPrompter},
        terminal::{Exit, Input},
    },
    snippets::{self, Snippet},
    ssh_config::{self, ParsedConfig},
    sync::{self, Backend},
    vault::VaultStatus,
    AppState,
};

type App<'a> = State<'a, AppState>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    version: &'static str,
    os: &'static str,
    arch: &'static str,
    mobile: bool,
}

#[tauri::command]
pub fn app_info() -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        mobile: cfg!(mobile),
    }
}

// Commands marked `async` run off the main thread. Key derivation is slow on
// purpose and would otherwise freeze the window.

#[tauri::command(async)]
pub fn vault_initialize(app: App) -> Result<VaultStatus> {
    app.vault.initialize(&app.db)
}

#[tauri::command(async)]
pub fn vault_unlock(app: App, password: String) -> Result<VaultStatus> {
    let result = app.vault.unlock(&app.db, &password);
    let kind = if result.is_ok() { "vault.unlock" } else { "vault.unlock_failed" };
    app.db.audit(kind, "", "")?;
    result?;
    app.vault.status(&app.db)
}

// These tasks must stop on lock and remain visible to the updater until
// their cancellation has actually closed the channel.
fn vault_bound_task(id: &str) -> bool {
    id.starts_with("batch:") || id.starts_with("docker-report:") || id.starts_with("docker-log:")
}

#[tauri::command(async)]
pub fn vault_lock(app: App) -> Result<VaultStatus> {
    app.vault.lock(&app.db)?;
    for (_, token) in app.monitors.lock().unwrap_or_else(|e| e.into_inner()).iter().filter(|(id,_)| vault_bound_task(id)) {
        token.cancel();
    }
    #[cfg(desktop)]
    app.local.clear();
    app.sudo.clear();
    app.docker.clear_idle();
    app.vault.status(&app.db)
}

#[tauri::command(async)]
pub fn vault_set_password(
    app: App,
    current: Option<String>,
    password: String,
) -> Result<VaultStatus> {
    app.vault.set_password(&app.db, current.as_deref(), &password)?;
    app.db.audit("vault.password_set", "", "")?;
    app.vault.status(&app.db)
}

#[tauri::command(async)]
pub fn vault_remove_password(app: App, current: String) -> Result<VaultStatus> {
    app.vault.remove_password(&app.db, &current)?;
    app.db.audit("vault.password_removed", "", "")?;
    app.vault.status(&app.db)
}

#[tauri::command(async)]
pub fn hosts_list(app: App) -> Result<Vec<Host>> {
    hosts::list(&app.db)
}

#[tauri::command(async)]
pub fn host_save(app: App, input: HostInput) -> Result<Host> {
    let kind = if input.id.is_some() { "host.update" } else { "host.create" };
    let host = hosts::save(&app.db, &app.vault, input)?;
    app.db.audit(kind, &host.name, &host.address)?;
    Ok(host)
}

#[tauri::command(async)]
pub fn host_set_favorite(app: App, id: String, favorite: bool) -> Result<()> {
    hosts::set_favorite(&app.db, &id, favorite)
}

#[tauri::command(async)]
pub fn host_delete(app: App, id: String) -> Result<()> {
    let host = hosts::get(&app.db, &id)?;
    hosts::delete(&app.db, &id)?;
    app.db.audit("host.delete", &host.name, &host.address)
}

#[tauri::command(async)]
pub fn proxies_list(app: App) -> Result<Vec<Proxy>> {
    proxies::list(&app.db)
}

#[tauri::command(async)]
pub fn proxy_save(app: App, input: ProxyInput) -> Result<Proxy> {
    proxies::save(&app.db, &app.vault, input)
}

#[tauri::command(async)]
pub fn proxy_delete(app: App, id: String) -> Result<()> {
    proxies::delete(&app.db, &id)
}

#[tauri::command(async)]
pub fn proxy_default(app: App) -> Result<Option<String>> {
    proxies::default_id(&app.db)
}

#[tauri::command(async)]
pub fn proxy_set_default(app: App, id: Option<String>) -> Result<()> {
    proxies::set_default(&app.db, id.as_deref())
}

fn default_config_path(handle: &tauri::AppHandle) -> Result<PathBuf> {
    handle
        .path()
        .home_dir()
        .map(|home| home.join(".ssh").join("config"))
        .map_err(|e| Error::Invalid(e.to_string()))
}

/// Parses pasted text, or the user's own `~/.ssh/config` when none is given.
#[tauri::command(async)]
pub fn ssh_config_preview(handle: tauri::AppHandle, text: Option<String>) -> Result<ParsedConfig> {
    let text = match text {
        Some(text) => text,
        None => std::fs::read_to_string(default_config_path(&handle)?)?,
    };
    Ok(ssh_config::parse(&text))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    imported: usize,
    /// Aliases whose key file could not be read; they were imported without it.
    missing_keys: Vec<String>,
}

#[tauri::command(async)]
pub fn ssh_config_import(
    handle: tauri::AppHandle,
    app: App,
    text: Option<String>,
    aliases: Vec<String>,
) -> Result<ImportReport> {
    let parsed = ssh_config_preview(handle.clone(), text)?;
    let home = handle.path().home_dir().map_err(|e| Error::Invalid(e.to_string()))?;
    let mut report = ImportReport { imported: 0, missing_keys: vec![] };
    let mut saved: Vec<(String, Host, Option<String>)> = vec![];

    for entry in parsed.hosts.into_iter().filter(|h| aliases.contains(&h.alias)) {
        let key = entry.identity_file.as_ref().and_then(|file| {
            let path = match file.strip_prefix("~/").or_else(|| file.strip_prefix("%d/")) {
                Some(rest) => home.join(rest),
                None => PathBuf::from(file),
            };
            std::fs::read_to_string(path).ok()
        });
        if entry.identity_file.is_some() && key.is_none() {
            report.missing_keys.push(entry.alias.clone());
        }
        let host = hosts::save(
            &app.db,
            &app.vault,
            HostInput {
                id: None,
                name: entry.alias.clone(),
                address: entry.address,
                port: entry.port,
                username: entry.username,
                auth: if key.is_some() { AuthKind::Key } else { AuthKind::Ask },
                group: String::new(),
                tags: vec![],
                note: String::new(),
                favorite: false,
                proxy: "inherit".into(),
                jump_host_id: None,
                password: None,
                private_key: key,
                passphrase: None,
            },
        )?;
        saved.push((entry.alias, host, entry.proxy_jump));
        report.imported += 1;
    }

    // Link jump hosts once every alias has an id.
    for (_, host, jump) in &saved {
        let Some(jump) = jump else { continue };
        let Some((_, target, _)) = saved.iter().find(|(alias, _, _)| alias == jump) else {
            continue;
        };
        hosts::set_jump(&app.db, &host.id, &target.id)?;
    }
    app.db.audit("host.import", "", &report.imported.to_string())?;
    Ok(report)
}

#[tauri::command(async)]
pub fn known_hosts_list(app: App) -> Result<Vec<KnownHost>> {
    known_hosts::list(&app.db)
}

#[tauri::command(async)]
pub fn known_host_forget(app: App, address: String, port: u16) -> Result<()> {
    known_hosts::forget(&app.db, &address, port)
}

#[tauri::command]
pub fn prompt_answer(app: App, id: String, answers: Answers) {
    app.prompts.answer(&id, answers);
}

/// Connects to `host:port` through a saved proxy and returns the time taken.
#[tauri::command]
pub async fn proxy_test(app: App<'_>, id: String, host: String, port: u16) -> Result<u64> {
    let endpoint = ssh::endpoint(&app.db, &app.vault, &proxies::get(&app.db, &id)?)?;
    let started = Instant::now();
    dial(Some(&endpoint), &host, port).await?;
    Ok(started.elapsed().as_millis() as u64)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickTarget {
    id: String,
    label: String,
    username: String,
    address: String,
    port: u16,
}

#[tauri::command]
pub fn quick_connect(app: App, address: String, password: Option<String>) -> Result<QuickTarget> {
    let (id, label) = app.sessions.add_quick(&address, password)?;
    let (username, address, port) = ssh::parse_address(&address)?;
    Ok(QuickTarget { id, label, username, address, port })
}

fn prompter(handle: &AppHandle, app: &AppState) -> Arc<dyn Prompter> {
    Arc::new(WindowPrompter { app: handle.clone(), pending: app.prompts.clone() })
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn terminal_open(
    handle: AppHandle,
    app: App<'_>,
    id: String,
    target: String,
    cols: u32,
    rows: u32,
    container: Option<String>,
    expected: Option<hosts::SavedTarget>,
    output: Channel<Response>,
    exit: Channel<Exit>,
) -> Result<()> {
    if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
    if let Some(saved) = &expected {
        if saved.id != target { return Err(Error::MonitorChanged); }
        saved.check(&app.db)?;
    }
    let mut reservation = app.terminals.reserve(id, cols, rows)?;
    let opening = async {
        let (connection, channel) = app.sessions.open_session(&app.db, &app.vault, prompter(&handle, &app), &target).await?;
        if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
        if let Some(saved) = &expected { saved.check(&app.db)?; }
        // The pool may still contain a live login predating an endpoint edit.
        monitor::check_peer(&app.db, &target, &connection.peer)?;
        Ok((connection, channel))
    };
    let result = reservation.during(opening).await;
    let subject = match hosts::get(&app.db, &target) {
        Ok(host) => host.name,
        Err(_) => "quick".into(),
    };
    let (kind, detail) = match &result {
        Ok(_) => ("ssh.connect", ""),
        Err(e) => ("ssh.connect_failed", e.code()),
    };
    app.db.audit(kind, &subject, detail)?;
    let (connection, channel) = result?;
    hosts::touch(&app.db, &target)?;
    let command = match container {
        Some(id) => {
            let entering = docker::enter(&connection, &app.sudo, &target, &id);
            Some(reservation.during(entering).await?)
        }
        None => None,
    };
    reservation
        .start(
            connection,
            channel,
            command,
            move |data| output.send(Response::new(data)).is_ok(),
            move |status| {
                let _ = exit.send(status);
            },
        )
        .await
}

#[tauri::command]
pub fn terminal_write(app: App, id: String, data: String) -> Result<()> {
    app.terminals.send(&id, Input::Data(data.into_bytes()))
}

#[tauri::command]
pub fn terminal_resize(app: App, id: String, cols: u32, rows: u32) -> Result<()> {
    app.terminals.send(&id, Input::Resize(cols, rows))
}

#[tauri::command]
pub fn terminal_ack(app: App, id: String, bytes: usize) {
    app.terminals.ack(&id, bytes);
}

#[tauri::command]
pub fn terminal_close(app: App, id: String) {
    // Already gone is fine: the shell may have ended by itself.
    let _ = app.terminals.send(&id, Input::Close);
}

pub(crate) async fn remote(handle: &AppHandle, app: &AppState, target: &str) -> Result<Arc<Remote>> {
    app.files.get(&app.sessions, &app.db, &app.vault, prompter(handle, app), target).await
}

/// Lists a folder. An empty path means the home folder.
#[tauri::command]
pub async fn files_list(
    handle: AppHandle, app: App<'_>, target: String, path: String, ssh_only: Option<bool>,
) -> Result<Listing> {
    if ssh_only == Some(true) {
        let connection = connection(&handle, &app, &target).await?;
        return crate::sftp::browse::list(&connection, &path).await;
    }
    let remote = remote(&handle, &app, &target).await?;
    app.files.list(&target, remote, &path).await
}

#[tauri::command]
pub fn files_close(app: App, target: String) {
    app.files.close(&target);
}

#[tauri::command]
pub async fn files_create_dir(handle: AppHandle, app: App<'_>, target: String, dir: String, name: String) -> Result<()> {
    remote(&handle, &app, &target).await?.create_dir(&dir, &name).await
}

#[tauri::command]
pub async fn files_create_file(handle: AppHandle, app: App<'_>, target: String, dir: String, name: String) -> Result<()> {
    remote(&handle, &app, &target).await?.create_file(&dir, &name).await
}

#[tauri::command]
pub async fn files_rename(handle: AppHandle, app: App<'_>, target: String, path: String, name: String) -> Result<()> {
    remote(&handle, &app, &target).await?.rename(&path, &name).await
}

#[tauri::command]
pub async fn files_chmod(handle: AppHandle, app: App<'_>, target: String, path: String, mode: u32) -> Result<()> {
    remote(&handle, &app, &target).await?.chmod(&path, mode).await
}

#[tauri::command]
pub async fn files_action(handle: AppHandle, app: App<'_>, target: String, paths: Vec<String>, dir: String, action: String) -> Result<()> {
    let remote = remote(&handle, &app, &target).await?;
    remote.action(&paths, &dir, &action).await?;
    app.db.audit("file.action", &target, &action)?;
    Ok(())
}

#[tauri::command]
pub async fn files_delete(handle: AppHandle, app: App<'_>, target: String, paths: Vec<String>) -> Result<()> {
    use futures_util::TryStreamExt;
    let remote = remote(&handle, &app, &target).await?;
    futures_util::stream::iter(paths.into_iter().map(Ok))
        .try_for_each_concurrent(8, |path| {
            let (remote, db) = (&remote, &app.db);
            async move {
                remote.delete(&path).await?;
                db.audit("file.delete", &path, "")
            }
        })
        .await
}

async fn editor_remote(handle: &AppHandle, app: &AppState, target: &str) -> Result<Arc<Remote>> {
    if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
    let files = remote(handle, app, target).await?;
    check_editor_peer(app, target, &files)?;
    Ok(files)
}

fn check_editor_peer(app: &AppState, target: &str, files: &Remote) -> Result<()> {
    if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
    monitor::check_peer(&app.db, target, &files.connection.peer)
}

#[tauri::command]
pub async fn files_read_text(handle: AppHandle, app: App<'_>, target: String, path: String) -> Result<TextFile> {
    let files = editor_remote(&handle, &app, &target).await?;
    let snapshot = files.read_text(&path).await?;
    check_editor_peer(&app, &target, &files)?;
    Ok(snapshot)
}

#[tauri::command]
pub async fn files_write_text(
    handle: AppHandle, app: App<'_>, target: String, path: String,
    text: String, revision: String, backup: bool,
) -> Result<String> {
    let files = editor_remote(&handle, &app, &target).await?;
    files.write_text(&path, &text, &revision, |current| {
        check_editor_peer(&app, &target, &files)?;
        if backup {
            crate::editor_history::Archive::sftp(&app.db, &app.vault, &target, &current.identity)?.capture(&current.text)?;
        }
        check_editor_peer(&app, &target, &files)
    }).await
}

#[tauri::command]
pub async fn files_text_history(
    handle: AppHandle, app: App<'_>, target: String, path: String, revision: String, clear: bool,
) -> Result<Vec<crate::editor_history::Version>> {
    let current = files_read_text(handle, app.clone(), target.clone(), path).await?;
    if current.revision != revision { return Err(Error::Conflict); }
    crate::editor_history::Archive::sftp(&app.db, &app.vault, &target, &current.identity)?.versions(clear)
}

/// Queues one transfer. Progress arrives as `transfer:update` events.
#[tauri::command]
pub async fn transfer_start(
    handle: AppHandle,
    app: App<'_>,
    target: String,
    upload: bool,
    source: String,
    target_dir: String,
    on_conflict: OnConflict,
) -> Result<String> {
    let remote = remote(&handle, &app, &target).await?;
    let direction = if upload {
        Direction::Upload
    } else {
        Direction::Download
    };
    Ok(app.transfers.spawn(
        remote,
        direction,
        source,
        target_dir,
        on_conflict,
        transfer_report(handle),
    ))
}

pub(crate) fn transfer_report(handle: AppHandle) -> Report {
    Arc::new(move |update: Update| {
        let _ = handle.emit("transfer:update", update);
    })
}

/// This query only reads local metadata; it must never open a session.
#[tauri::command]
pub fn downloads_pending(app: App) -> Result<Vec<recovery::Pending>> {
    let mut jobs = recovery::list(&app.db, &app.vault)?;
    jobs.extend(recovery::upload::list(&app.db, &app.vault)?);
    Ok(jobs)
}

#[tauri::command]
pub async fn upload_save(
    handle: AppHandle,
    app: App<'_>,
    target: String,
    source: PathBuf,
    target_dir: String,
) -> Result<String> {
    let remote = remote(&handle, &app, &target).await?;
    let job = recovery::upload::Job::create(app.db.clone(), &app.vault, &remote, target, source, target_dir).await?;
    Ok(job.spawn(&app.transfers, remote, transfer_report(handle)))
}

#[tauri::command]
pub async fn upload_continue(handle: AppHandle, app: App<'_>, id: String) -> Result<String> {
    let record = recovery::upload::Record::load(&app.db, &app.vault, &id)?;
    record.check_host(&app.db)?;
    let connection = connection(&handle, &app, &record.target).await?;
    let channel = connection.open_session().await?;
    let remote = Arc::new(Remote::open(connection, channel).await?);
    let job = recovery::upload::Job::reopen(app.db.clone(), id, record, &remote)?;
    Ok(job.spawn(&app.transfers, remote, transfer_report(handle)))
}

#[tauri::command]
pub fn upload_forget(app: App, id: String) -> Result<()> {
    recovery::upload::forget(&app.db, &app.vault, &app.transfers, &id)
}

#[tauri::command]
pub async fn download_save(
    handle: AppHandle,
    app: App<'_>,
    target: String,
    source: String,
    target_dir: PathBuf,
) -> Result<String> {
    let remote = remote(&handle, &app, &target).await?;
    let job = recovery::Job::create(app.db.clone(), &app.vault, &remote, target, source, target_dir).await?;
    Ok(job.spawn(&app.transfers, remote, transfer_report(handle)))
}

#[tauri::command]
pub async fn download_continue(handle: AppHandle, app: App<'_>, id: String) -> Result<String> {
    let record = recovery::Record::load(&app.db, &app.vault, &id)?;
    record.check_host(&app.db)?;
    let connection = connection(&handle, &app, &record.target).await?;
    let channel = connection.open_session().await?;
    let remote = Arc::new(Remote::open(connection, channel).await?);
    let job = recovery::Job::reopen(app.db.clone(), id, record, &remote)?;
    Ok(job.spawn(&app.transfers, remote, transfer_report(handle)))
}

#[tauri::command]
pub async fn download_discard(app: App<'_>, id: String, remove_part: bool) -> Result<()> {
    recovery::discard(&app.db, &app.vault, &id, remove_part)
}

#[tauri::command(async)]
pub fn transfer_policy(app: App, policy: Option<Policy>) -> Result<Policy> {
    if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
    if let Some(value) = policy { app.transfers.configure(&app.db, value)?; }
    Ok(app.transfers.policy())
}

#[tauri::command]
pub fn transfer_pause(app: App, id: String, paused: bool) {
    app.transfers.pause(&id, paused);
}

#[tauri::command]
pub fn transfer_cancel(app: App, id: String) {
    app.transfers.cancel(&id);
}

async fn connection(handle: &AppHandle, app: &AppState, target: &str) -> Result<Arc<ssh::client::Connection>> {
    app.sessions.get(&app.db, &app.vault, prompter(handle, app), target).await
}

#[tauri::command]
pub async fn diagnose(handle: AppHandle, app: App<'_>, target: String) -> Result<ops::diagnostics::Report> {
    if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
    let connection = connection(&handle, &app, &target).await?;
    monitor::check_peer(&app.db, &target, &connection.peer)?;
    if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
    Ok(ops::diagnostics::inspect(&connection).await)
}

#[tauri::command]
pub async fn batch_run(handle: AppHandle, app: App<'_>, id: String, targets: Vec<ops::batch::Target>, command: String, events: Channel<serde_json::Value>) -> Result<Vec<ops::batch::Row>> {
    if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
    let cancel = tokio_util::sync::CancellationToken::new();
    {
        let mut tasks = app.monitors.lock().unwrap_or_else(|e| e.into_inner());
        if !id.starts_with("batch:") || tasks.keys().any(|key| key.starts_with("batch:")) {
            return Err(Error::Invalid("Invalid or overlapping batch".into()));
        }
        tasks.insert(id.clone(), cancel.clone());
    }
    let result = ops::batch::run(&app, prompter(&handle, &app), targets, &command, &cancel, events).await;
    app.monitors.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    result
}

#[tauri::command]
pub async fn nas_storage(handle: AppHandle, app: App<'_>, target: String, expected: hosts::SavedTarget) -> Result<ops::diagnostics::Storage> {
    let ssh = checked_target_connection(&handle, &app, &target, Some(expected)).await?;
    ops::diagnostics::storage(&ssh).await
}

#[tauri::command]
pub async fn nas_inventory(handle: AppHandle, app: App<'_>, target: String, elevated: bool) -> Result<ops::nas::Inventory> {
    if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
    let connection = connection(&handle, &app, &target).await?;
    monitor::check_peer(&app.db, &target, &connection.peer)?;
    if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
    ops::nas::read(&connection, &app.sudo, &target, elevated).await
}

/// A separate user action, never part of the connection probe or a timer.
#[tauri::command]
pub async fn nas_drives(handle: AppHandle, app: App<'_>, target: String, elevated: bool) -> Result<ops::smart::Snapshot> {
    if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
    let connection = connection(&handle, &app, &target).await?;
    monitor::check_peer(&app.db, &target, &connection.peer)?;
    if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
    ops::smart::read(&connection, &app.sudo, &target, elevated).await
}

/// Milliseconds until the server's SSH banner arrives. Hosts behind a jump
/// host return `None`, because measuring them would require logging in.
#[tauri::command]
pub async fn host_latency(app: App<'_>, id: String) -> Result<Option<u64>> {
    use tokio::io::AsyncReadExt;
    let host = hosts::get(&app.db, &id)?;
    if host.jump_host_id.is_some() {
        return Ok(None);
    }
    let proxy = proxies::resolve(&app.db, &host.proxy)?;
    let proxy = proxy.map(|p| ssh::endpoint(&app.db, &app.vault, &p)).transpose()?;
    let started = Instant::now();
    let mut stream = dial(proxy.as_ref(), &host.address, host.port).await?;
    let mut banner = [0u8; 4];
    tokio::time::timeout(std::time::Duration::from_secs(10), stream.read_exact(&mut banner))
        .await
        .map_err(|_| Error::Timeout)??;
    if &banner != b"SSH-" {
        return Err(Error::Ssh("this port does not speak SSH".into()));
    }
    Ok(Some(started.elapsed().as_millis() as u64))
}

#[tauri::command]
pub async fn monitor_start(
    handle: AppHandle,
    app: App<'_>,
    id: String,
    target: String,
    samples: Channel<monitor::Sample>,
) -> Result<()> {
    if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
    let cancel = tokio_util::sync::CancellationToken::new();
    app.monitors.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), cancel.clone());
    let result = async {
        // Removing a dashboard card must also withdraw a pending SSH prompt.
        // Keep all exits inside this future so the registry is always cleared.
        let (connection, channel) = tokio::select! {
            () = cancel.cancelled() => return Ok(()),
            opened = app.sessions.open_session(&app.db, &app.vault, prompter(&handle, &app), &target) => opened?,
        };
        if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
        let peer = connection.peer.clone();
        monitor::check_peer(&app.db, &target, &peer)?;
        let mut recorder = ops::history::Recorder::default();
        monitor::watch(connection, channel, cancel, |sample| {
            if !app.vault.is_unlocked() { return false; }
            // Local storage errors must not tear down live SSH monitoring.
            let _ = recorder.observe(&app.db, &target, &peer, &sample);
            samples.send(sample).is_ok()
        }).await
    }.await;
    app.monitors.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    result
}

#[tauri::command(async)]
pub fn metric_history(app: App<'_>, target: String, hours: u16, action: String) -> Result<ops::history::History> {
    if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
    ops::history::query(&app.db, &target, hours, &action, crate::db::now_ms())
}

#[tauri::command]
pub fn monitor_stop(app: App, id: String) {
    let mut tasks = app.monitors.lock().unwrap_or_else(|e| e.into_inner());
    let token = if vault_bound_task(&id) { tasks.get(&id).cloned() } else { tasks.remove(&id) };
    if let Some(token) = token { token.cancel(); }
}

#[tauri::command]
pub async fn sudo_unlock(handle: AppHandle, app: App<'_>, target: String, password: String) -> Result<()> {
    let connection = connection(&handle, &app, &target).await?;
    app.sudo.unlock(&connection, &target, password).await
}

#[tauri::command]
pub async fn processes_list(handle: AppHandle, app: App<'_>, target: String) -> Result<Vec<Process>> {
    ops::processes(&*connection(&handle, &app, &target).await?).await
}

#[tauri::command]
pub async fn process_kill(handle: AppHandle, app: App<'_>, target: String, pid: u32, force: bool) -> Result<()> {
    let connection = connection(&handle, &app, &target).await?;
    ops::kill(&connection, &app.sudo, &target, pid, force).await?;
    app.db.audit("process.kill", &pid.to_string(), "")
}

#[tauri::command]
pub async fn services_list(handle: AppHandle, app: App<'_>, target: String) -> Result<Vec<Service>> {
    ops::services(&*connection(&handle, &app, &target).await?).await
}

#[tauri::command]
pub async fn service_action(
    handle: AppHandle,
    app: App<'_>,
    target: String,
    name: String,
    action: ServiceAction,
) -> Result<()> {
    let connection = connection(&handle, &app, &target).await?;
    ops::service_action(&connection, &app.sudo, &target, &name, action).await?;
    app.db.audit("service.action", &name, &format!("{action:?}").to_lowercase())
}

#[tauri::command]
pub async fn service_logs(handle: AppHandle, app: App<'_>, target: String, name: String) -> Result<String> {
    let connection = connection(&handle, &app, &target).await?;
    ops::service_logs(&connection, &app.sudo, &target, &name).await
}

#[tauri::command]
pub async fn schedules_list(handle: AppHandle, app: App<'_>, target: String) -> Result<Schedules> {
    let connection = connection(&handle, &app, &target).await?;
    ops::schedules(&connection, &app.sudo, &target).await
}

#[tauri::command]
pub async fn crontab_save(handle: AppHandle, app: App<'_>, target: String, expected: String, text: String) -> Result<()> {
    let connection = connection(&handle, &app, &target).await?;
    ops::save_crontab(&connection, &expected, &text).await?;
    app.db.audit("crontab.save", "", "")
}

fn method(name: &str) -> Result<hyper::Method> {
    match name {
        "GET" => Ok(hyper::Method::GET),
        "POST" => Ok(hyper::Method::POST),
        "DELETE" => Ok(hyper::Method::DELETE),
        _ => Err(Error::Invalid("unsupported method".into())),
    }
}

async fn docker_connection(
    handle: &AppHandle, app: &AppState, target: &str, expected: Option<hosts::SavedTarget>,
) -> Result<Arc<ssh::client::Connection>> {
    if expected.is_some() || target.starts_with("quick:") {
        return checked_target_connection(handle, app, target, expected).await;
    }
    let ssh = connection(handle, app, target).await?;
    monitor::check_peer(&app.db, target, &ssh.peer)?;
    Ok(ssh)
}

#[tauri::command]
pub async fn docker_call(
    handle: AppHandle,
    app: App<'_>,
    target: String,
    verb: String,
    path: String,
    body: Option<serde_json::Value>,
    expected: Option<hosts::SavedTarget>,
) -> Result<serde_json::Value> {
    let verb = method(&verb)?;
    let connection = docker_connection(&handle, &app, &target, expected).await?;
    let reply =
        app.docker.call(&connection, &app.sudo, &target, verb.clone(), &path, body.as_ref()).await?;
    if verb != hyper::Method::GET {
        app.db.audit("docker.call", &path, verb.as_str())?;
    }
    Ok(reply)
}

/// Streams a reply until it ends or `monitor_stop` is called with `id`.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn docker_stream(
    handle: AppHandle,
    app: App<'_>,
    id: String,
    target: String,
    verb: String,
    path: String,
    demultiplex: bool,
    output: Channel<Response>,
    expected: Option<hosts::SavedTarget>,
) -> Result<()> {
    let verb = method(&verb)?;
    let cancel = tokio_util::sync::CancellationToken::new();
    {
        let mut tasks = app.monitors.lock().unwrap_or_else(|e| e.into_inner());
        if tasks.contains_key(&id) || (id.starts_with("docker-log:") && tasks.iter()
            .filter(|(key, token)| key.starts_with("docker-log:") && !token.is_cancelled()).count() >= 4) {
            return Err(Error::Conflict);
        }
        tasks.insert(id.clone(), cancel.clone());
    }
    // Stop even if SSH setup or Docker response headers are still pending.
    let result = tokio::select! {
        biased;
        () = cancel.cancelled() => Ok(()),
        result = async {
            let connection = if id.starts_with("docker-log:") {
                checked_target_connection(&handle, &app, &target, expected).await?
            } else {
                docker_connection(&handle, &app, &target, expected).await?
            };
            let send = move |data| output.send(Response::new(data)).is_ok();
            app.docker
                .stream(&connection, &app.sudo, &target, verb, &path, demultiplex, cancel.clone(), send)
                .await
        } => result,
    };
    app.monitors.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    result
}

#[tauri::command]
pub async fn compose_read(handle: AppHandle, app: App<'_>, target: String, document: crate::compose::Document) -> Result<crate::compose::Snapshot> {
    let connection = connection(&handle, &app, &target).await?;
    monitor::check_peer(&app.db, &target, &connection.peer)?;
    document.read(&connection).await
}

/// Require access to the same SSH peer and file as the open editor. Restoring
/// a version only edits a draft; publication still goes through compose_edit.
#[tauri::command]
pub async fn compose_history(
    handle: AppHandle, app: App<'_>, target: String, document: crate::compose::Document,
    revision: String, clear: bool,
) -> Result<Vec<crate::editor_history::Version>> {
    let ssh = connection(&handle, &app, &target).await?;
    monitor::check_peer(&app.db, &target, &ssh.peer)?;
    if document.read(&ssh).await?.revision != revision { return Err(Error::Conflict); }
    let archive = crate::editor_history::Archive::new(&app.db, &app.vault, &target, &ssh.peer, &document)?;
    archive.versions(clear)
}

#[tauri::command]
pub async fn compose_edit(handle: AppHandle, app: App<'_>, target: String, document: crate::compose::Document, yaml: String, revision: String, save: bool) -> Result<String> {
    let connection = connection(&handle, &app, &target).await?;
    monitor::check_peer(&app.db, &target, &connection.peer)?;
    let archive = if save && !target.starts_with("quick:") {
        Some(crate::editor_history::Archive::new(&app.db, &app.vault, &target, &connection.peer, &document)?)
    } else { None };
    let next = document.check_or_save(&connection, &yaml, &revision, save, archive.as_ref()).await?;
    if save { app.db.audit("docker.compose", &document.name, "edit")?; }
    Ok(next)
}

/// Bound the number of outstanding read-only requests even across multiple dialogs.
#[tauri::command]
pub async fn docker_report(
    handle: AppHandle, app: App<'_>, id: String, target: String,
    expected: Option<hosts::SavedTarget>, query: docker::report::Query,
) -> Result<serde_json::Value> {
    let cancel = tokio_util::sync::CancellationToken::new();
    {
        let mut tasks = app.monitors.lock().unwrap_or_else(|e| e.into_inner());
        if !id.starts_with("docker-report:") || tasks.contains_key(&id)
            || tasks.iter().filter(|(key, token)| key.starts_with("docker-report:") && !token.is_cancelled()).count() >= 4 {
            return Err(Error::Conflict);
        }
        tasks.insert(id.clone(), cancel.clone());
    }
    let result = tokio::select! {
        biased;
        () = cancel.cancelled() => Err(Error::Cancelled),
        result = async {
            let ssh = checked_target_connection(&handle, &app, &target, expected).await?;
            query.run(&app.docker, &ssh, &app.sudo, &target).await
        } => result,
    };
    app.monitors.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    result
}

async fn checked_target_connection(
    handle: &AppHandle, app: &AppState, target: &str, expected: Option<hosts::SavedTarget>,
) -> Result<Arc<ssh::client::Connection>> {
    let check = || {
        if !app.vault.is_unlocked() { return Err(Error::VaultLocked); }
        match &expected {
            Some(host) if host.id == target => host.check(&app.db),
            None if target.starts_with("quick:") => Ok(()),
            _ => Err(Error::MonitorChanged),
        }
    };
    check()?;
    let ssh = connection(handle, app, target).await?;
    check()?;
    monitor::check_peer(&app.db, target, &ssh.peer)?;
    Ok(ssh)
}

/// Validate the supplied YAML over stdin. Saving is a separate, exclusive
/// operation as the login user: never interpret an SFTP path in a shell.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn compose_prepare(
    handle: AppHandle, app: App<'_>, target: String, project: String, directory: String,
    yaml: String, save: bool, expected: Option<hosts::SavedTarget>,
) -> Result<()> {
    use crate::sftp::transfer::quote;
    if !crate::compose::valid_name(&project)
        || yaml.len()>128*1024 || yaml.trim().is_empty() || yaml.contains('\0') {
        return Err(Error::Invalid("Invalid project, absolute directory or YAML (128 KiB max)".into()));
    }
    let prelude = crate::compose::directory_check(&directory)?;
    let connection = checked_target_connection(&handle, &app, &target, expected).await?;
    let cmd=format!("{prelude}$COMPOSE -p {} --project-directory {} -f - config -q",quote(&project),quote(&directory));
    ops::checked(docker::run(&connection,&app.sudo,&target,&cmd,yaml.as_bytes()).await?)?;
    if save {
        let command=format!("{prelude}umask 077; set -C; test ! -e compose.yaml && test ! -L compose.yaml && cat > compose.yaml");
        ops::checked(connection.exec_with(&command,yaml.as_bytes()).await?)?;
        app.db.audit("docker.compose", &project, "create")?;
    }
    Ok(())
}

/// Runs `docker compose` for a project and returns its output.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn compose_run(
    handle: AppHandle,
    app: App<'_>,
    target: String,
    project: String,
    directory: String,
    files: Vec<String>,
    action: String,
    expected: Option<hosts::SavedTarget>,
) -> Result<String> {
    let document = crate::compose::Document {
        name: project,
        directory,
        path: files.first().cloned().unwrap_or_default(),
        files,
    };
    let command = document.command(&action)?;
    let connection = checked_target_connection(&handle, &app, &target, expected).await?;
    let output = docker::run(&connection, &app.sudo, &target, &command, b"").await?;
    if output.code == Some(42) { return Err(Error::Denied); }
    app.db.audit("docker.compose", &document.name, &action)?;
    ops::checked(output)
}

#[tauri::command(async)]
pub fn snippets_list(app: App) -> Result<Vec<Snippet>> {
    snippets::list(&app.db)
}

#[tauri::command(async)]
pub fn snippet_save(app: App, snippet: Snippet) -> Result<Snippet> {
    snippets::save(&app.db, snippet)
}

#[tauri::command(async)]
pub fn snippet_delete(app: App, id: String) -> Result<()> {
    snippets::delete(&app.db, &id)
}

#[tauri::command(async)]
pub fn settings_get(app: App) -> Result<Option<serde_json::Value>> {
    Ok(sync::read_settings(&app.db)?.map(|s| s.value))
}

#[tauri::command(async)]
pub fn settings_save(app: App, value: serde_json::Value) -> Result<()> {
    sync::write_settings(&app.db, value)
}

#[derive(Serialize)]
pub struct AuditEntry {
    at: i64,
    kind: String,
    subject: String,
    detail: String,
}

#[tauri::command(async)]
pub fn audit_list(app: App) -> Result<Vec<AuditEntry>> {
    let conn = app.db.conn();
    let mut stmt =
        conn.prepare("SELECT at, kind, subject, detail FROM audit ORDER BY id DESC LIMIT 1000")?;
    let rows = stmt
        .query_map([], |r| {
            Ok(AuditEntry { at: r.get(0)?, kind: r.get(1)?, subject: r.get(2)?, detail: r.get(3)? })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// Sync settings as shown in the UI, without the secrets.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    backend: Backend,
    has_passphrase: bool,
    auto: bool,
    settings: bool,
    last_sync: Option<i64>,
}

#[tauri::command(async)]
pub fn sync_status(app: App) -> Result<SyncStatus> {
    let mut config = sync::read_config(&app.db, &app.vault)?;
    if let Backend::Webdav { password, .. } = &mut config.backend {
        password.clear();
    }
    Ok(SyncStatus {
        has_passphrase: !config.passphrase.is_empty(),
        backend: config.backend,
        auto: config.auto,
        settings: config.settings,
        last_sync: config.last_sync,
    })
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncInput {
    backend: Backend,
    /// Absent keeps the stored passphrase.
    passphrase: Option<String>,
    auto: bool,
    settings: bool,
}

/// Fills in the secrets the UI left blank. The stored password is only reused
/// for the same server, so it cannot be sent to a different one.
fn complete(app: &AppState, input: SyncInput) -> Result<sync::Config> {
    let old = sync::read_config(&app.db, &app.vault)?;
    let mut backend = input.backend;
    if let (
        Backend::Webdav { url, username, password, .. },
        Backend::Webdav { url: old_url, username: old_username, password: old_password, .. },
    ) = (&mut backend, &old.backend)
    {
        if password.is_empty() && url == old_url && username == old_username {
            password.clone_from(old_password);
        }
    }
    let passphrase = match input.passphrase {
        Some(p) if p.chars().count() < crate::vault::MIN_PASSWORD_CHARS => {
            return Err(Error::Invalid("the sync passphrase needs at least 8 characters".into()));
        }
        Some(p) => p,
        None => old.passphrase,
    };
    Ok(sync::Config {
        last_sync: old.last_sync.filter(|_| old.backend == backend),
        backend,
        passphrase,
        auto: input.auto,
        settings: input.settings,
    })
}

fn sync_proxy(app: &AppState) -> Result<Option<ssh::dial::ProxyEndpoint>> {
    let proxy = proxies::resolve(&app.db, "inherit")?;
    proxy.map(|p| ssh::endpoint(&app.db, &app.vault, &p)).transpose()
}

#[tauri::command(async)]
pub fn sync_configure(app: App, input: SyncInput) -> Result<()> {
    let config = complete(&app, input)?;
    sync::write_config(&app.db, &app.vault, &config)
}

#[tauri::command]
pub async fn sync_test(app: App<'_>, input: SyncInput) -> Result<()> {
    let config = complete(&app, input)?;
    sync::store::test(&config, sync_proxy(&app)?.as_ref()).await
}

#[tauri::command]
pub async fn sync_now(app: App<'_>) -> Result<usize> {
    let _running = app.syncing.lock().await;
    let config = sync::read_config(&app.db, &app.vault)?;
    let changed =
        sync::store::sync(&app.db, &app.vault, &config, sync_proxy(&app)?.as_ref()).await?;
    // Read again: the user may have changed the settings meanwhile.
    let mut config = sync::read_config(&app.db, &app.vault)?;
    config.last_sync = Some(crate::db::now_ms());
    sync::write_config(&app.db, &app.vault, &config)?;
    Ok(changed)
}

#[tauri::command(async)]
pub fn sync_export(app: App, passphrase: String) -> Result<String> {
    if passphrase.chars().count() < crate::vault::MIN_PASSWORD_CHARS {
        return Err(Error::Invalid("the passphrase needs at least 8 characters".into()));
    }
    let file = sync::encode(&sync::collect(&app.db, &app.vault, true)?, &passphrase)?;
    app.db.audit("sync.export", "", "")?;
    String::from_utf8(file).map_err(|e| Error::Invalid(e.to_string()))
}

#[tauri::command(async)]
pub fn sync_import(app: App, text: String, passphrase: String) -> Result<usize> {
    let changed =
        sync::merge(&app.db, &app.vault, sync::decode(text.as_bytes(), &passphrase)?, true)?;
    app.db.audit("sync.import", "", &changed.to_string())?;
    Ok(changed)
}

const PAIRING_PREFIX: &str = "qshell-pair:";

/// Contains the sync login and passphrase in the clear. The UI warns about
/// this before showing it.
#[tauri::command(async)]
pub fn sync_pairing_code(app: App) -> Result<String> {
    let config = sync::read_config(&app.db, &app.vault)?;
    if !matches!(config.backend, Backend::Webdav { .. }) || config.passphrase.is_empty() {
        return Err(Error::Invalid("set up WebDAV sync first".into()));
    }
    app.db.audit("sync.pairing_shown", "", "")?;
    Ok(format!("{PAIRING_PREFIX}{}", serde_json::to_string(&(config.backend, config.passphrase))?))
}

#[tauri::command(async)]
pub fn sync_pair(app: App, code: String) -> Result<()> {
    let invalid = || Error::Invalid("this is not a QShell pairing code".into());
    let body = code.trim().strip_prefix(PAIRING_PREFIX).ok_or_else(invalid)?;
    let (backend, passphrase): (Backend, String) =
        serde_json::from_str(body).map_err(|_| invalid())?;
    if !matches!(backend, Backend::Webdav { .. }) {
        return Err(invalid());
    }
    let config = sync::Config { backend, passphrase, ..Default::default() };
    sync::write_config(&app.db, &app.vault, &config)?;
    app.db.audit("sync.paired", "", "")
}

#[derive(Serialize)]
pub struct Deployment {
    url: String,
    username: String,
    password: String,
}

/// Starts a WebDAV container on a server and returns how to reach it.
#[tauri::command]
pub async fn sync_deploy(handle: AppHandle, app: App<'_>, target: String, port: u16) -> Result<Deployment> {
    let connection = connection(&handle, &app, &target).await?;
    let username = "qshell".to_owned();
    let password: String =
        crate::vault::random_bytes::<16>().iter().map(|b| format!("{b:02x}")).collect();
    // The password travels on stdin, so it never shows up in a process list.
    let script = format!(
        "read -r RCLONE_PASS; export RCLONE_PASS; docker run -d --name qshell-sync \
         --restart unless-stopped -p {port}:8080 -v qshell-sync:/data \
         -e RCLONE_USER={username} -e RCLONE_PASS rclone/rclone serve webdav /data --addr :8080 2>&1"
    );
    let input = format!("{password}\n");
    let output =
        docker::run(&connection, &app.sudo, &target, &script, input.as_bytes()).await?;
    ops::checked(output)?;
    let route = app.sessions.route(&app.db, &app.vault, &target)?;
    let address = route.hops.last().map(|h| h.address.clone()).unwrap_or_default();
    let address = if address.contains(':') { format!("[{address}]") } else { address };
    app.db.audit("sync.deploy", &address, "")?;
    Ok(Deployment { url: format!("http://{address}:{port}/"), username, password })
}

/// Writes a file to a path the user picked in a save dialog.
#[tauri::command]
pub async fn text_export(path: PathBuf, text: String) -> Result<()> {
    Ok(tokio::fs::write(path, text).await?)
}

#[tauri::command(async)]
pub fn forwards_list(app: App, host_id: String) -> Result<Vec<Forward>> {
    forward::list(&app.db, &host_id)
}

#[tauri::command(async)]
pub fn forward_save(app: App, forward: Forward) -> Result<Forward> {
    forward::save(&app.db, forward)
}

#[tauri::command(async)]
pub fn forward_delete(app: App, id: String) -> Result<()> {
    forward::delete(&app.db, &id)
}

/// Runs a rule until `monitor_stop` is called with its id.
#[tauri::command]
pub async fn forward_start(handle: AppHandle, app: App<'_>, id: String, ready: Channel<bool>) -> Result<()> {
    let rule = forward::get(&app.db, &id)?;
    let cancel = tokio_util::sync::CancellationToken::new();
    app.monitors.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), cancel.clone());
    let result = match connection(&handle, &app, &rule.host_id).await {
        Ok(connection) => {
            app.db.audit("forward.start", &format!("{}:{}", rule.bind_address, rule.bind_port), "")?;
            forward::run(connection, rule, cancel, move || drop(ready.send(true))).await
        }
        Err(error) => Err(error),
    };
    app.monitors.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    result
}

pub const STAGING: &str = "staging";

fn staging_dir(handle: &AppHandle, id: &str) -> Result<PathBuf> {
    let id = uuid::Uuid::parse_str(id).map_err(|_| Error::Invalid("invalid id".into()))?;
    let base = handle.path().app_data_dir().map_err(|e| Error::Invalid(e.to_string()))?;
    Ok(base.join(STAGING).join(id.to_string()))
}

/// Phones hand files to the web page without a path, so the page sends them
/// here in pieces. Returns the path to upload from.
#[tauri::command]
pub async fn upload_stage(handle: AppHandle, id: String, name: String, data: String) -> Result<PathBuf> {
    use base64::{prelude::BASE64_STANDARD, Engine};
    use tokio::io::AsyncWriteExt;
    // Base64, because Android's WebView cannot send binary request bodies.
    let chunk =
        BASE64_STANDARD.decode(data).map_err(|_| Error::Invalid("invalid upload".into()))?;
    let dir = staging_dir(&handle, &id)?;
    tokio::fs::create_dir_all(&dir).await?;
    let path = dir.join(crate::sftp::transfer::local_name(&name));
    let mut file = tokio::fs::OpenOptions::new().create(true).append(true).open(&path).await?;
    file.write_all(&chunk).await?;
    file.flush().await?;
    Ok(path)
}

#[tauri::command]
pub async fn upload_unstage(handle: AppHandle, id: String) -> Result<()> {
    let _ = tokio::fs::remove_dir_all(staging_dir(&handle, &id)?).await;
    Ok(())
}

/// Where downloads go on phones, which have no folder picker.
#[tauri::command]
pub fn download_dir(handle: AppHandle) -> Result<PathBuf> {
    // Visible in the system's Files app. Older Android versions do not allow
    // it, so fall back to the app's own folder.
    let shared = PathBuf::from("/storage/emulated/0/Download/QShell");
    if cfg!(target_os = "android") && std::fs::create_dir_all(&shared).is_ok() {
        return Ok(shared);
    }
    let paths = handle.path();
    let own = if cfg!(target_os = "ios") { paths.document_dir() } else { paths.download_dir() };
    let own = own.map_err(|e| Error::Invalid(e.to_string()))?;
    std::fs::create_dir_all(&own)?;
    Ok(own)
}
