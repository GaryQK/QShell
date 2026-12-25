//! The dual pane never accepts a local root path from JavaScript. A grant
//! comes from the native picker and is valid for one browser session only.
use crate::{
    commands,
    error::{Error, Result},
    sftp::transfer::{Direction, OnConflict},
    AppState,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

#[derive(Default)]
pub struct Browser(Mutex<Option<(String, PathBuf)>>);
impl Browser {
    pub fn clear(&self) {
        self.0.lock().unwrap().take();
    }
    fn close(&self, token: &str) {
        let mut active = self.0.lock().unwrap();
        if active.as_ref().is_some_and(|(id, _)| id == token) {
            active.take();
        }
    }
    fn root(&self, token: &str) -> Result<PathBuf> {
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(id, _)| id == token)
            .map(|(_, root)| root.clone())
            .ok_or(Error::Denied)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    name: String,
    is_dir: bool,
    size: u64,
}
#[derive(Serialize)]
pub struct Listing {
    token: String,
    root: String,
    relative: String,
    entries: Vec<Entry>,
}

fn ordinary(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    meta.is_file() || meta.is_dir()
}
fn valid(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
        && (!cfg!(windows) || !name.ends_with(['.', ' ']))
}

/// Resolve each component separately: even a junction pointing back inside is
/// not browsable. Check the root itself again after a queued job waits.
pub(crate) fn resolve(root: &Path, relative: &str) -> Result<PathBuf> {
    if !ordinary(&fs::symlink_metadata(root)?) || root.canonicalize()? != root {
        return Err(Error::Denied);
    }
    let mut path = root.to_owned();
    if relative.is_empty() {
        return Ok(path);
    }
    for name in relative.split('/') {
        if !valid(name) {
            return Err(Error::Denied);
        }
        path.push(name);
        if !ordinary(&fs::symlink_metadata(&path)?) {
            return Err(Error::Denied);
        }
    }
    let path = path.canonicalize()?;
    if !path.starts_with(root) {
        return Err(Error::Denied);
    }
    Ok(path)
}
fn list(root: &Path, token: String, relative: String) -> Result<Listing> {
    let dir = resolve(root, &relative)?;
    let mut entries = vec![];
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(meta) = entry.metadata() else { continue };
        if valid(&name) && ordinary(&meta) {
            entries.push(Entry {
                name,
                is_dir: meta.is_dir(),
                size: meta.len(),
            });
        }
    }
    entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
    let root = root
        .to_string_lossy()
        .replace(r"\\?\UNC\", r"\\")
        .trim_start_matches(r"\\?\")
        .to_owned();
    Ok(Listing {
        token,
        root,
        relative,
        entries,
    })
}

#[tauri::command(async)]
pub fn local_pick(handle: AppHandle, app: State<'_, AppState>) -> Result<Option<Listing>> {
    if !app.vault.is_unlocked() {
        return Err(Error::VaultLocked);
    }
    let Some(folder) = handle.dialog().file().blocking_pick_folder() else {
        return Ok(None);
    };
    let root = folder
        .into_path()
        .map_err(|_| Error::Denied)?
        .canonicalize()?;
    let token = uuid::Uuid::new_v4().to_string();
    let listing = list(&root, token.clone(), String::new())?;
    let mut active = app.local.0.lock().unwrap();
    if !app.vault.is_unlocked() {
        return Err(Error::VaultLocked);
    }
    *active = Some((token, root));
    Ok(Some(listing))
}
#[tauri::command(async)]
pub fn local_list(app: State<'_, AppState>, token: String, relative: String) -> Result<Listing> {
    if !app.vault.is_unlocked() {
        return Err(Error::VaultLocked);
    }
    list(&app.local.root(&token)?, token, relative)
}
#[tauri::command]
pub fn local_close(app: State<'_, AppState>, token: String) {
    app.local.close(&token);
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    token: String,
    target: String,
    upload: bool,
    source: String,
    target_dir: String,
    on_conflict: OnConflict,
}

#[tauri::command]
pub async fn pane_transfer(
    handle: AppHandle,
    app: State<'_, AppState>,
    request: Request,
) -> Result<String> {
    let Request {
        token,
        target,
        upload,
        source,
        target_dir,
        on_conflict,
    } = request;
    if !app.vault.is_unlocked() {
        return Err(Error::VaultLocked);
    }
    let (direction, relative, remote_path) = if upload {
        (Direction::Upload, source, target_dir)
    } else {
        (Direction::Download, target_dir, source)
    };
    if !remote_path.starts_with('/')
        || remote_path.contains('\0')
        || remote_path.split('/').any(|s| matches!(s, ".." | "."))
        || (upload && relative.is_empty())
        || (!upload && remote_path.ends_with('/'))
    {
        return Err(Error::Denied);
    }
    app.local.root(&token)?;
    let remote = commands::remote(&handle, &app, &target).await?;
    let root = app.local.root(&token)?;
    Ok(app.transfers.spawn_pane(
        remote,
        direction,
        (root, relative),
        remote_path,
        on_conflict,
        commands::transfer_report(handle),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_grant_is_scoped_and_revocable() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        fs::write(root.join("test"), "a").unwrap();
        let browser = Browser::default();
        *browser.0.lock().unwrap() = Some(("key".into(), root.clone()));
        browser.close("previous");
        assert_eq!(browser.root("key").unwrap(), root);
        assert!(browser.root("wrong").is_err());
        assert_eq!(
            list(&root, "key".into(), String::new())
                .unwrap()
                .entries
                .len(),
            1
        );
        assert_eq!(resolve(&root, "test").unwrap(), root.join("test"));
        for bad in [
            "../test",
            "/test",
            ".",
            "test:stream",
            r"..\test",
            r"C:\test",
            "test/..",
        ] {
            assert!(resolve(&root, bad).is_err());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&root, root.join("link")).unwrap();
            assert!(resolve(&root, "link/test").is_err());
            fs::remove_file(root.join("link")).unwrap();
        }
        browser.close("key");
        assert!(browser.root("key").is_err());
        fs::remove_file(root.join("test")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
