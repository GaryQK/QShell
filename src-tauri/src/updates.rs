//! Release metadata is public. Only the native updater holds the signed package;
//! the webview can neither supply an installer URL nor pass bytes to install.
use std::time::Duration;

use semver::Version;
use serde::{Deserialize, Serialize};
use tauri::AppHandle;
#[cfg(desktop)]
use tauri::{ipc::Channel, Manager, State};
#[cfg(desktop)]
use tauri_plugin_updater::{Error, Update, UpdaterExt};

const LATEST: &str = "https://api.github.com/repos/GaryQK/QShell/releases/latest";
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    body: Option<String>,
    draft: bool,
    prerelease: bool,
    #[cfg(desktop)]
    assets: Vec<Asset>,
}

#[cfg(desktop)]
#[derive(Deserialize)]
struct Asset {
    name: String,
}

#[derive(Serialize)]
pub struct Available {
    version: String,
    notes: String,
    installable: bool,
}

/// One process-local slot for the release selected by the last successful check.
/// Commands hold its lock across I/O and fail fast on contention so another
/// check cannot swap the manifest during a download or installation.
#[cfg(desktop)]
#[derive(Default)]
pub struct Pending(tokio::sync::Mutex<Option<Package>>);

#[cfg(desktop)]
struct Package {
    update: Update,
    /// None until the updater verifies both the signature and the signed version.
    bytes: Option<Vec<u8>>,
}

/// Accept only stable upgrades. Build metadata alone does not change precedence.
fn newer(tag: &str, current: &Version) -> Result<Option<Version>> {
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).map_err(|_| "manifest")?;
    Ok((version.pre.is_empty() && version.cmp_precedence(current).is_gt()).then_some(version))
}

/// A missing public release or a rate limit tells us nothing about whether the
/// installed version is current. Report each separately from a successful check.
async fn latest() -> Result<Release> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .https_only(true)
        .user_agent(concat!("QShell/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(15));
    #[cfg(mobile)]
    let client = client.tls_certs_only(
        webpki_root_certs::TLS_SERVER_ROOT_CERTS
            .iter()
            .filter_map(|der| reqwest::Certificate::from_der(der).ok()),
    );
    let response = client
        .build()
        .map_err(|_| "network")?
        .get(LATEST)
        .send()
        .await
        .map_err(|_| "network")?;
    match response.status().as_u16() {
        404 => Err("unpublished"),
        403 | 429 => Err("limited"),
        200 => response.json().await.map_err(|_| "manifest"),
        _ => Err("network"),
    }
}

/// Restrict the package URL in the manifest to one asset of this exact tag.
/// This origin check does not replace signature verification of the download.
#[cfg(desktop)]
fn trusted_asset(url: &reqwest::Url, tag: &str) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("github.com")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url
            .path()
            .strip_prefix(&format!("/GaryQK/QShell/releases/download/{tag}/"))
            .is_some_and(|file| !file.is_empty() && !file.contains('/'))
}

/// The release API and latest.json can advance between requests. Reject mixed
/// versions rather than installing a package under another release’s notes.
/// A missing platform, unlike a malformed manifest, permits manual download.
#[cfg(desktop)]
async fn package(app: &AppHandle, tag: &str, version: &str) -> Result<Option<Package>> {
    let updater = app
        .updater_builder()
        .timeout(Duration::from_secs(15))
        .configure_client(|client| client.https_only(true))
        .build()
        .map_err(|_| "manifest")?;
    let mut update = match updater.check().await {
        Ok(Some(update)) => update,
        Err(Error::TargetNotFound(_) | Error::TargetsNotFound(_)) => return Ok(None),
        Err(Error::Reqwest(_)) => return Err("network"),
        _ => return Err("manifest"),
    };
    if update.version != version
        || update.signature.is_empty()
        || !trusted_asset(&update.download_url, tag)
    {
        return Err("manifest");
    }
    update.timeout = Some(Duration::from_secs(600));
    Ok(Some(Package {
        update,
        bytes: None,
    }))
}

/// `None` means no upgrade. An upgrade with `installable == false` still has
/// release notes but needs the releases page, e.g. on mobile.
#[tauri::command]
pub async fn update_check(app: AppHandle) -> Result<Option<Available>> {
    #[cfg(desktop)]
    let pending = app.state::<Pending>();
    #[cfg(desktop)]
    let mut state = pending.0.try_lock().map_err(|_| "busy")?;
    let release = latest().await?;
    if release.draft || release.prerelease {
        return Err("manifest");
    }
    let Some(version) = newer(&release.tag_name, &app.package_info().version)? else {
        #[cfg(desktop)]
        state.take();
        return Ok(None);
    };
    #[cfg(desktop)]
    let installable = {
        *state = if release.assets.iter().any(|a| a.name == "latest.json") {
            package(&app, &release.tag_name, &version.to_string()).await?
        } else {
            None
        };
        state.is_some()
    };
    #[cfg(mobile)]
    let installable = false;
    Ok(Some(Available {
        version: version.to_string(),
        notes: release
            .body
            .unwrap_or_default()
            .chars()
            .take(8000)
            .collect(),
        installable,
    }))
}

#[cfg(desktop)]
#[derive(Serialize)]
pub struct Progress {
    downloaded: u64,
    total: Option<u64>,
}

/// Treat the UI version as a precondition, never as a new download target.
/// A failed verification leaves the selected release available for retry.
#[cfg(desktop)]
#[tauri::command]
pub async fn update_download(
    pending: State<'_, Pending>,
    version: String,
    progress: Channel<Progress>,
) -> Result<()> {
    let mut state = pending.0.try_lock().map_err(|_| "busy")?;
    let package = state
        .as_mut()
        .filter(|p| p.update.version == version)
        .ok_or("manifest")?;
    if package.bytes.is_some() {
        return Ok(());
    }
    let mut downloaded = 0;
    let mut last = std::time::Instant::now();
    let bytes = package
        .update
        .download(
            |size, total| {
                downloaded += size as u64;
                // Limit IPC traffic. Only a known size identifies the last chunk.
                if last.elapsed() >= Duration::from_millis(150) || total == Some(downloaded) {
                    let _ = progress.send(Progress { downloaded, total });
                    last = std::time::Instant::now();
                }
            },
            || {},
        )
        .await
        .map_err(|e| match e {
            Error::Minisign(_)
            | Error::Base64(_)
            | Error::SignatureUtf8(_)
            | Error::SignedVersionMismatch { .. }
            | Error::MissingSignedVersion => "signature",
            _ => "downloadFailed",
        })?;
    package.bytes = Some(bytes);
    Ok(())
}

/// Both install paths use the verified bytes. On window close, leave the app
/// closed instead of launching it again after the installer finishes.
#[cfg(desktop)]
#[tauri::command]
pub async fn update_install(
    app: AppHandle,
    pending: State<'_, Pending>,
    version: String,
    on_exit: bool,
) -> Result<()> {
    let state = pending.0.try_lock().map_err(|_| "busy")?;
    let package = state
        .as_ref()
        .filter(|p| p.update.version == version)
        .ok_or("manifest")?;
    let bytes = package.bytes.as_ref().ok_or("downloadFailed")?;
    // Recheck at the point of installation, not just before a long download.
    let core = app.state::<crate::AppState>();
    let _sync = core.syncing.try_lock().map_err(|_| "active")?;
    if core.terminals.is_active()
        || core.transfers.is_active()
        || !core
            .monitors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
        || !core.vault.status(&core.db).is_ok_and(|s| s.unlocked)
    {
        return Err("active");
    }
    package
        .update
        .clone()
        .restart_after_install(!on_exit)
        .install(bytes)
        .map_err(|_| "installFailed")?;
    if !on_exit {
        app.request_restart();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_stable_versions_numerically_without_build_metadata() {
        let current = Version::new(1, 2, 3);
        for tag in ["v1.2.3", "1.2.3+build2", "1.0.1", "v2.0.0-beta.1"] {
            assert_eq!(newer(tag, &current), Ok(None));
        }
        assert_eq!(newer("v1.10.0", &current), Ok(Some(Version::new(1, 10, 0))));
        assert_eq!(newer("invalid", &current), Err("manifest"));
    }

    #[cfg(desktop)]
    #[test]
    fn package_must_match_repository_and_release() {
        let url = "https://github.com/GaryQK/QShell/releases/download/v1.0.0/QShell.exe";
        assert!(trusted_asset(&url.parse().unwrap(), "v1.0.0"));
        assert!(!trusted_asset(&url.parse().unwrap(), "v1.0.1"));
        for bad in [
            url.replace("https", "http"),
            url.replace("github.com", "github.com.invalid"),
            url.replace("GaryQK", "other"),
        ] {
            assert!(!trusted_asset(&bad.parse().unwrap(), "v1.0.0"));
        }
    }
}
