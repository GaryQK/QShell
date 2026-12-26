mod commands;
mod compose;
#[cfg(desktop)]
mod desktop;
mod db;
mod docker;
mod editor_history;
mod error;
mod hosts;
#[cfg(desktop)]
mod local;
mod ops;
mod proxies;
mod sftp;
mod snippets;
mod ssh;
mod ssh_config;
mod sync;
mod updates;
mod vault;

use std::sync::Arc;

use tauri::Manager;

/// Shared native state. SSH logins are pooled independently of the terminal,
/// file and monitoring channels that borrow them.
pub struct AppState {
    pub db: Arc<db::Db>,
    pub vault: vault::Vault,
    pub sessions: ssh::Sessions,
    pub terminals: Arc<ssh::terminal::Terminals>,
    pub files: sftp::Files,
    #[cfg(desktop)]
    pub local: local::Browser,
    pub transfers: Arc<sftp::transfer::Transfers>,
    pub sudo: ops::Sudo,
    pub docker: docker::Docker,
    /// Held while a sync runs, so that two never overlap.
    pub syncing: tokio::sync::Mutex<()>,
    /// Batch commands, metrics, Docker streams and port forwards share the same cancellation API.
    /// The updater also checks this registry for work that a restart would interrupt.
    pub monitors: std::sync::Mutex<std::collections::HashMap<String, tokio_util::sync::CancellationToken>>,
    pub prompts: Arc<ssh::prompt::Pending>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updates::Pending::default());
    #[cfg(mobile)]
    let builder = builder.plugin(tauri_plugin_barcode_scanner::init());
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            #[cfg(desktop)]
            desktop::setup(app);
            let dir = match std::env::var_os("QSHELL_DATA_DIR") {
                Some(dir) => dir.into(),
                None => app.path().app_data_dir()?,
            };
            std::fs::create_dir_all(&dir)?;
            // Host names and the audit log are not encrypted, so keep other users
            // of this computer out. On Windows the profile folder already does.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
            }
            // Left over from uploads that never finished.
            let _ = std::fs::remove_dir_all(dir.join(commands::STAGING));
            let db = Arc::new(db::Db::open(&dir.join("qshell.db"))?);
            app.manage(AppState {
                transfers: Arc::new(sftp::transfer::Transfers::load(&db)?),
                db,
                vault: vault::Vault::new(Box::new(vault::SystemKeyStore)),
                sessions: ssh::Sessions::default(),
                terminals: Arc::default(),
                files: sftp::Files::default(),
                #[cfg(desktop)]
                local: Default::default(),
                sudo: ops::Sudo::default(),
                docker: docker::Docker::default(),
                syncing: Default::default(),
                monitors: Default::default(),
                prompts: Arc::default(),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            #[cfg(desktop)]
            desktop::hide_to_tray,
            #[cfg(desktop)]
            desktop::active_jobs,
            commands::diagnose,
            commands::nas_drives,
            commands::nas_storage,
            commands::nas_inventory,
            commands::batch_run,
            commands::transfer_policy,
            updates::update_check,
            #[cfg(desktop)]
            updates::update_download,
            #[cfg(desktop)]
            updates::update_install,
            commands::vault_initialize,
            commands::vault_unlock,
            commands::vault_lock,
            commands::vault_set_password,
            commands::vault_remove_password,
            commands::hosts_list,
            commands::host_save,
            commands::host_set_favorite,
            commands::host_delete,
            commands::proxies_list,
            commands::proxy_save,
            commands::proxy_delete,
            commands::proxy_default,
            commands::proxy_set_default,
            commands::ssh_config_preview,
            commands::ssh_config_import,
            commands::known_hosts_list,
            commands::known_host_forget,
            commands::prompt_answer,
            commands::proxy_test,
            commands::quick_connect,
            commands::terminal_open,
            commands::terminal_write,
            commands::terminal_resize,
            commands::terminal_ack,
            commands::terminal_close,
            #[cfg(desktop)]
            local::local_pick,
            #[cfg(desktop)]
            local::local_list,
            #[cfg(desktop)]
            local::local_close,
            #[cfg(desktop)]
            local::pane_transfer,
            commands::files_list,
            commands::files_close,
            commands::files_create_dir,
            commands::files_create_file,
            commands::files_rename,
            commands::files_chmod,
            commands::files_action,
            commands::files_delete,
            commands::files_read_text,
            commands::files_write_text,
            commands::files_text_history,
            commands::transfer_start,
            commands::downloads_pending,
            commands::upload_save,
            commands::upload_continue,
            commands::upload_forget,
            commands::download_save,
            commands::download_continue,
            commands::download_discard,
            commands::transfer_pause,
            commands::transfer_cancel,
            commands::host_latency,
            commands::metric_history,
            commands::monitor_start,
            commands::monitor_stop,
            commands::sudo_unlock,
            commands::processes_list,
            commands::process_kill,
            commands::services_list,
            commands::service_action,
            commands::service_logs,
            commands::schedules_list,
            commands::crontab_save,
            commands::docker_call,
            commands::docker_report,
            commands::docker_stream,
            commands::compose_read,
            commands::compose_edit,
            commands::compose_history,
            commands::compose_prepare,
            commands::compose_run,
            commands::snippets_list,
            commands::snippet_save,
            commands::snippet_delete,
            commands::settings_get,
            commands::settings_save,
            commands::audit_list,
            commands::sync_status,
            commands::sync_configure,
            commands::sync_test,
            commands::sync_now,
            commands::sync_export,
            commands::sync_import,
            commands::sync_pairing_code,
            commands::sync_pair,
            commands::sync_deploy,
            commands::text_export,
            commands::upload_stage,
            commands::upload_unstage,
            commands::download_dir,
            commands::forwards_list,
            commands::forward_save,
            commands::forward_delete,
            commands::forward_start,
        ])
        .run(tauri::generate_context!())
        .expect("failed to start QShell");
}
