use tauri::{
    menu::MenuBuilder,
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    App, AppHandle, Emitter, Manager,
};

/// Neither hiding nor showing the window is certain to cause a window event.
const VISIBILITY: &str = "window:visibility";

fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        let _ = app.emit(VISIBILITY, ());
    }
}

pub fn setup(app: &mut App) {
    let Some(icon) = app.default_window_icon() else {
        return;
    };
    let Ok(menu) = MenuBuilder::new(app)
        .text("restore", "Open QShell")
        .text("quit", "Quit QShell")
        .build()
    else {
        return;
    };
    let _ = TrayIconBuilder::with_id("qshell")
        .icon(icon.clone())
        .menu(&menu)
        .tooltip("QShell")
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                show(tray.app_handle());
            }
        })
        .on_menu_event(|app, event| {
            show(app);
            if event.id().as_ref() == "quit" {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.close();
                }
            }
        })
        .build(app);
}

#[tauri::command]
pub fn hide_to_tray(app: AppHandle) -> Result<(), String> {
    if app.tray_by_id("qshell").is_none() {
        return Err("Tray unavailable".into());
    }
    app.get_webview_window("main")
        .ok_or("Missing window")?
        .hide()
        .map_err(|e| e.to_string())?;
    let _ = app.emit(VISIBILITY, ());
    Ok(())
}

#[tauri::command]
pub fn active_jobs(app: tauri::State<'_, crate::AppState>) -> bool {
    app.terminals.is_active()
        || app.transfers.is_active()
        || app.syncing.try_lock().is_err()
        || !app
            .monitors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
}
