//! Where the encrypted sync file is kept.

use std::{path::Path, time::Duration};

use reqwest::{header, Client, Method, RequestBuilder, StatusCode, Url};

use super::{collect, decode, encode, merge, Backend, Config, FILE_NAME};
use crate::{
    db::Db,
    error::{Error, Result},
    proxies::ProxyKind,
    ssh::dial::ProxyEndpoint,
    vault::Vault,
};

const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
const ATTEMPTS: u32 = 6;

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        // The full chain holds the useful part, such as a certificate problem.
        // The URL is dropped because it may contain credentials.
        let error = error.without_url();
        let mut message = error.to_string();
        let mut source = std::error::Error::source(&error);
        while let Some(cause) = source {
            message = format!("{message}: {cause}");
            source = cause.source();
        }
        Self::Sync(message)
    }
}

/// The file as last seen, with the tag used to detect concurrent writes.
struct Snapshot {
    bytes: Vec<u8>,
    etag: Option<String>,
}

struct Webdav {
    client: Client,
    folder: Url,
    file: Url,
    username: String,
    password: String,
}

impl Webdav {
    fn new(
        url: &str,
        username: &str,
        password: &str,
        allow_invalid_certs: bool,
        proxy: Option<&ProxyEndpoint>,
    ) -> Result<Self> {
        let invalid = || Error::Invalid("enter a valid WebDAV address".into());
        let folder =
            Url::parse(&format!("{}/", url.trim().trim_end_matches('/'))).map_err(|_| invalid())?;
        if !matches!(folder.scheme(), "http" | "https") {
            return Err(invalid());
        }
        let file = folder.join(FILE_NAME).map_err(|_| invalid())?;

        // Only fails if a provider is installed already, which is fine. ring is
        // chosen because aws-lc needs extra build tools on Windows and mobile.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut builder = Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .user_agent(concat!("QShell/", env!("CARGO_PKG_VERSION")))
            .tls_danger_accept_invalid_certs(allow_invalid_certs);
        // The system verifier needs extra Java glue on Android, so mobile
        // builds carry Mozilla's root certificates instead.
        if cfg!(mobile) && !allow_invalid_certs {
            let roots = webpki_root_certs::TLS_SERVER_ROOT_CERTS
                .iter()
                .filter_map(|der| reqwest::Certificate::from_der(der).ok());
            builder = builder.tls_certs_only(roots);
        }
        if let Some(p) = proxy {
            let scheme = match p.kind {
                ProxyKind::Socks5 => "socks5h",
                ProxyKind::Socks4a => "socks4a",
                ProxyKind::Http => "http",
                ProxyKind::Command => {
                    return Err(Error::Proxy("sync cannot use a proxy command".into()))
                }
            };
            let host = if p.address.contains(':') && !p.address.starts_with('[') {
                format!("[{}]", p.address)
            } else {
                p.address.clone()
            };
            let mut via = reqwest::Proxy::all(format!("{scheme}://{host}:{}", p.port))?;
            if !p.username.is_empty() {
                via = via.basic_auth(&p.username, &p.password);
            }
            builder = builder.proxy(via);
        }
        Ok(Self {
            client: builder.build()?,
            folder,
            file,
            username: username.into(),
            password: password.into(),
        })
    }

    fn request(&self, method: Method, url: &Url) -> RequestBuilder {
        let request = self.client.request(method, url.clone());
        if self.username.is_empty() {
            request
        } else {
            request.basic_auth(&self.username, Some(&self.password))
        }
    }

    async fn read(&self) -> Result<Option<Snapshot>> {
        let mut response = self
            .request(Method::GET, &self.file)
            .header(header::CACHE_CONTROL, "no-cache")
            .send()
            .await?;
        // Some servers answer 409 when the folder itself is missing.
        if matches!(response.status(), StatusCode::NOT_FOUND | StatusCode::CONFLICT) {
            return Ok(None);
        }
        check(response.status())?;
        let etag = response
            .headers()
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let mut bytes = vec![];
        while let Some(chunk) = response.chunk().await? {
            bytes.extend_from_slice(&chunk);
            if bytes.len() > MAX_FILE_BYTES {
                return Err(Error::Sync("the sync file is too large".into()));
            }
        }
        Ok(Some(Snapshot { bytes, etag }))
    }

    /// Returns false if another device wrote the file in the meantime.
    async fn write(&self, bytes: Vec<u8>, seen: Option<&Snapshot>) -> Result<bool> {
        let put = || {
            let request = self
                .request(Method::PUT, &self.file)
                .header(header::CONTENT_TYPE, "application/json")
                .body(bytes.clone());
            match seen {
                None => request.header(header::IF_NONE_MATCH, "*"),
                // Weak tags cannot be used for If-Match.
                Some(Snapshot { etag: Some(etag), .. }) if !etag.starts_with("W/") => {
                    request.header(header::IF_MATCH, etag)
                }
                Some(_) => request,
            }
        };
        // Not every server honours the conditions above, so look once more.
        let now = self.read().await?;
        if now.as_ref().map(|s| &s.bytes) != seen.map(|s| &s.bytes) {
            return Ok(false);
        }
        let mut status = put().send().await?.status();
        if matches!(status, StatusCode::NOT_FOUND | StatusCode::CONFLICT) {
            self.create_folder().await?;
            status = put().send().await?.status();
        }
        if matches!(status, StatusCode::PRECONDITION_FAILED | StatusCode::LOCKED) {
            return Ok(false);
        }
        check(status)?;
        // Servers such as rclone ignore the conditions, so two devices can
        // both succeed. Reading back shows whether ours is the one that stayed.
        tokio::time::sleep(Duration::from_millis(300)).await;
        Ok(self.read().await?.is_some_and(|s| s.bytes == bytes))
    }

    async fn create_folder(&self) -> Result<()> {
        let mkcol = Method::from_bytes(b"MKCOL").expect("valid method");
        let mut url = self.folder.clone();
        let parts: Vec<String> =
            self.folder.path().split('/').filter(|p| !p.is_empty()).map(Into::into).collect();
        for depth in 1..=parts.len() {
            url.set_path(&format!("/{}/", parts[..depth].join("/")));
            // Parents usually exist or are off limits. The PUT that follows
            // decides whether this worked.
            self.request(mkcol.clone(), &url).send().await?;
        }
        Ok(())
    }
}

fn check(status: StatusCode) -> Result<()> {
    match status {
        s if s.is_success() => Ok(()),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(Error::SyncLogin),
        s => Err(Error::Sync(format!("the server answered with status {s}"))),
    }
}

enum Store {
    Webdav(Box<Webdav>),
    Folder(std::path::PathBuf),
}

impl Store {
    fn open(backend: &Backend, proxy: Option<&ProxyEndpoint>) -> Result<Self> {
        match backend {
            Backend::Off => Err(Error::Invalid("choose where to sync first".into())),
            Backend::Webdav { url, username, password, allow_invalid_certs } => Ok(Self::Webdav(
                Box::new(Webdav::new(url, username, password, *allow_invalid_certs, proxy)?),
            )),
            Backend::Folder { path } => {
                if !Path::new(path).is_dir() {
                    return Err(Error::NotFound("folder"));
                }
                Ok(Self::Folder(Path::new(path).join(FILE_NAME)))
            }
        }
    }

    async fn read(&self) -> Result<Option<Snapshot>> {
        match self {
            Self::Webdav(dav) => dav.read().await,
            Self::Folder(file) => match tokio::fs::read(file).await {
                Ok(bytes) => Ok(Some(Snapshot { bytes, etag: None })),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            },
        }
    }

    async fn write(&self, bytes: Vec<u8>, seen: Option<&Snapshot>) -> Result<bool> {
        match self {
            Self::Webdav(dav) => dav.write(bytes, seen).await,
            Self::Folder(file) => {
                if self.read().await?.map(|s| s.bytes).as_ref() != seen.map(|s| &s.bytes) {
                    return Ok(false);
                }
                let part = file.with_extension("json.part");
                tokio::fs::write(&part, bytes).await?;
                tokio::fs::rename(&part, file).await?;
                Ok(true)
            }
        }
    }
}

/// Checks the address and login without changing anything.
pub async fn test(config: &Config, proxy: Option<&ProxyEndpoint>) -> Result<()> {
    if let Some(found) = Store::open(&config.backend, proxy)?.read().await? {
        decode(&found.bytes, &config.passphrase)?;
    }
    Ok(())
}

/// Merges both ways and returns how many local records changed.
pub async fn sync(
    db: &Db,
    vault: &Vault,
    config: &Config,
    proxy: Option<&ProxyEndpoint>,
) -> Result<usize> {
    if config.passphrase.is_empty() {
        return Err(Error::Invalid("set a sync passphrase first".into()));
    }
    let store = Store::open(&config.backend, proxy)?;
    let mut changed = 0;
    for attempt in 0..ATTEMPTS {
        if attempt > 0 {
            // A random wait keeps two devices from colliding again.
            let jitter = u64::from(crate::vault::random_bytes::<1>()[0]) * 3;
            tokio::time::sleep(Duration::from_millis(200 * u64::from(attempt) + jitter)).await;
        }
        let seen = store.read().await?;
        let mut current = None;
        if let Some(found) = &seen {
            // An unreadable file stops here and is never overwritten.
            let mut payload = match decode(&found.bytes, &config.passphrase) {
                // Possibly caught halfway through another device's upload.
                Err(Error::Invalid(_)) if attempt < 2 => continue,
                payload => payload?,
            };
            if !config.settings {
                // Keep what other devices share even though this one opted out.
                current = payload.settings.clone();
            }
            let before = serde_json::to_vec(&payload)?;
            if !config.settings {
                payload.settings = None;
            }
            changed += merge(db, vault, payload, config.settings)?;
            let mut merged = collect(db, vault, config.settings)?;
            if !config.settings {
                merged.settings = current.clone();
            }
            if serde_json::to_vec(&merged)? == before {
                return Ok(changed); // Nothing new to upload.
            }
        }
        let mut merged = collect(db, vault, config.settings)?;
        if !config.settings {
            merged.settings = current;
        }
        if store.write(encode(&merged, &config.passphrase)?, seen.as_ref()).await? {
            return Ok(changed);
        }
    }
    Err(Error::Sync("other devices keep changing the file, try again shortly".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::tests::{add_host, device, names};

    fn folder(path: &Path) -> Config {
        Config {
            backend: Backend::Folder { path: path.to_str().unwrap().into() },
            passphrase: "long passphrase".into(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn folder_sync_converges_and_protects_foreign_files() {
        let dir = std::env::temp_dir().join(format!("qshell-sync-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let config = folder(&dir);
        let (a, b) = (device(), device());
        add_host(&a, None, "one");
        add_host(&b, None, "two");
        assert_eq!(sync(&a.0, &a.1, &config, None).await.unwrap(), 0);
        assert_eq!(sync(&b.0, &b.1, &config, None).await.unwrap(), 1);
        assert_eq!(sync(&a.0, &a.1, &config, None).await.unwrap(), 1);
        assert_eq!(names(&a), names(&b));

        let file = dir.join(FILE_NAME);
        let before = std::fs::read(&file).unwrap();
        sync(&a.0, &a.1, &config, None).await.unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), before, "no upload without changes");

        let wrong = Config { passphrase: "something else".into(), ..config };
        add_host(&a, None, "three");
        assert!(matches!(sync(&a.0, &a.1, &wrong, None).await, Err(Error::SyncPassphrase)));
        assert_eq!(std::fs::read(&file).unwrap(), before, "must not overwrite");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    #[ignore = "needs docker/test"]
    async fn webdav_sync_direct_and_through_proxies() {
        let config = |host: &str, password: &str, path: &str| Config {
            backend: Backend::Webdav {
                url: format!("http://{host}/{path}"),
                username: "sync".into(),
                password: password.into(),
                allow_invalid_certs: false,
            },
            passphrase: "long passphrase".into(),
            ..Default::default()
        };
        let path = format!("nested/{}", uuid::Uuid::new_v4());
        let local = config("127.0.0.1:22028", "sync-pass", &path);
        let (a, b) = (device(), device());
        add_host(&a, None, "one");
        add_host(&b, None, "two");
        test(&local, None).await.unwrap();
        sync(&a.0, &a.1, &local, None).await.unwrap();
        for (kind, port) in
            [(ProxyKind::Socks5, 22080), (ProxyKind::Socks4a, 22081), (ProxyKind::Http, 22082)]
        {
            let proxy = ProxyEndpoint {
                kind,
                address: "127.0.0.1".into(),
                port,
                username: "proxyuser".into(),
                password: "proxypass".into(),
                approved: true,
            };
            let inside = config("webdav:8080", "sync-pass", &path);
            sync(&b.0, &b.1, &inside, Some(&proxy)).await.unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        }
        sync(&a.0, &a.1, &local, None).await.unwrap();
        assert_eq!((names(&a), names(&b)), (vec!["one".into(), "two".into()], vec!["one".into(), "two".into()]));

        let denied = sync(&a.0, &a.1, &config("127.0.0.1:22028", "wrong", &path), None).await;
        assert!(matches!(denied, Err(Error::SyncLogin)));

        // Both devices write at once; neither change may be lost.
        add_host(&a, None, "three");
        add_host(&b, None, "four");
        let (x, y) = tokio::join!(sync(&a.0, &a.1, &local, None), sync(&b.0, &b.1, &local, None));
        x.unwrap();
        y.unwrap();
        for d in [&a, &b, &a] {
            sync(&d.0, &d.1, &local, None).await.unwrap();
        }
        assert_eq!(names(&a), ["four", "one", "three", "two"]);
        assert_eq!(names(&b), names(&a));
    }
}
