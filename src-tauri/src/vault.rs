//! Envelope encryption for stored credentials.
//!
//! A random data key (DEK) encrypts every secret. The DEK itself is stored
//! wrapped by a key-encryption key (KEK), which is either held by the system
//! keychain or derived from the user's master password with Argon2id.

use std::sync::{Mutex, MutexGuard};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    aead::{rand_core::RngCore, Aead, OsRng, Payload},
    KeyInit, XChaCha20Poly1305, XNonce,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    db::{meta_get, meta_set, Db},
    error::{Error, Result},
};

pub type Key = Zeroizing<[u8; 32]>;

const META_VAULT: &str = "vault";
const WRAP_AAD: &[u8] = b"qshell/dek/v1";
const FORMAT_V1: u8 = 1;
const NONCE_LEN: usize = 24;
pub const MIN_PASSWORD_CHARS: usize = 8;

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

/// Output layout: format byte, 24-byte nonce, ciphertext with tag.
pub fn seal(key: &Key, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    let nonce = random_bytes::<NONCE_LEN>();
    let ciphertext = XChaCha20Poly1305::new(key.as_ref().into())
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plaintext, aad })
        .map_err(|_| Error::Crypto)?;
    let mut out = Vec::with_capacity(1 + NONCE_LEN + ciphertext.len());
    out.push(FORMAT_V1);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

pub fn open(key: &Key, aad: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    if sealed.len() <= 1 + NONCE_LEN || sealed[0] != FORMAT_V1 {
        return Err(Error::Crypto);
    }
    let (nonce, ciphertext) = sealed[1..].split_at(NONCE_LEN);
    XChaCha20Poly1305::new(key.as_ref().into())
        .decrypt(XNonce::from_slice(nonce), Payload { msg: ciphertext, aad })
        .map(Zeroizing::new)
        .map_err(|_| Error::Crypto)
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Kdf {
    pub salt: [u8; 16],
    pub memory_kib: u32,
    pub iterations: u32,
    pub lanes: u32,
}

impl Kdf {
    pub fn generate() -> Self {
        Self { salt: random_bytes(), memory_kib: 64 * 1024, iterations: 3, lanes: 1 }
    }

    pub fn derive(&self, password: &str) -> Result<Key> {
        let params = Params::new(self.memory_kib, self.iterations, self.lanes, Some(32))
            .map_err(|e| Error::Invalid(e.to_string()))?;
        let mut key = Zeroizing::new([0u8; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(password.as_bytes(), &self.salt, key.as_mut())
            .map_err(|e| Error::Invalid(e.to_string()))?;
        Ok(key)
    }
}

/// Where the KEK lives when no master password is set. Every database has its
/// own `id`, so a second database can never overwrite the first one's key.
pub trait KeyStore: Send + Sync {
    fn get(&self, id: &str) -> Result<Option<Key>>;
    fn set(&self, id: &str, key: &Key) -> Result<()>;
    fn delete(&self, id: &str) -> Result<()>;
}

/// The operating system keychain. Mobile builds report it as unavailable, so
/// the vault asks for a master password there.
pub struct SystemKeyStore;

#[cfg(desktop)]
impl SystemKeyStore {
    fn entry(id: &str) -> Result<keyring::Entry> {
        keyring::Entry::new("io.github.garyqk.qshell", &format!("vault-key-{id}"))
            .map_err(|e| Error::Keychain(e.to_string()))
    }
}

#[cfg(desktop)]
impl KeyStore for SystemKeyStore {
    fn get(&self, id: &str) -> Result<Option<Key>> {
        match Self::entry(id)?.get_secret() {
            Ok(secret) => {
                let secret = Zeroizing::new(secret);
                let bytes: [u8; 32] = secret.as_slice().try_into().map_err(|_| Error::Crypto)?;
                Ok(Some(Zeroizing::new(bytes)))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(Error::Keychain(e.to_string())),
        }
    }

    fn set(&self, id: &str, key: &Key) -> Result<()> {
        Self::entry(id)?
            .set_secret(key.as_ref())
            .map_err(|e| Error::Keychain(e.to_string()))
    }

    fn delete(&self, id: &str) -> Result<()> {
        match Self::entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(Error::Keychain(e.to_string())),
        }
    }
}

#[cfg(mobile)]
impl KeyStore for SystemKeyStore {
    fn get(&self, _: &str) -> Result<Option<Key>> {
        Err(Error::Keychain("not supported on this platform".into()))
    }
    fn set(&self, _: &str, _: &Key) -> Result<()> {
        Err(Error::Keychain("not supported on this platform".into()))
    }
    fn delete(&self, _: &str) -> Result<()> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Header {
    /// Names this database's entry in the keychain.
    id: String,
    /// Present when a master password protects the vault.
    kdf: Option<Kdf>,
    wrapped_dek: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum VaultMode {
    /// No key exists yet and the keychain is unavailable.
    SetupRequired,
    Keychain,
    Password,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultStatus {
    pub mode: VaultMode,
    pub unlocked: bool,
}

pub struct Vault {
    dek: Mutex<Option<Key>>,
    store: Box<dyn KeyStore>,
}

impl Vault {
    pub fn new(store: Box<dyn KeyStore>) -> Self {
        Self { dek: Mutex::new(None), store }
    }

    pub fn is_unlocked(&self) -> bool {
        self.slot().is_some()
    }

    fn slot(&self) -> MutexGuard<'_, Option<Key>> {
        self.dek.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn header(db: &Db) -> Result<Option<Header>> {
        meta_get(&db.conn(), META_VAULT)?
            .map(|raw| serde_json::from_slice(&raw).map_err(Into::into))
            .transpose()
    }

    fn save_header(db: &Db, header: &Header) -> Result<()> {
        meta_set(&db.conn(), META_VAULT, &serde_json::to_vec(header)?)
    }

    fn unwrap_dek(kek: &Key, header: &Header) -> Result<Key> {
        let raw = open(kek, WRAP_AAD, &header.wrapped_dek)?;
        let bytes: [u8; 32] = raw.as_slice().try_into().map_err(|_| Error::Crypto)?;
        Ok(Zeroizing::new(bytes))
    }

    /// Opens the vault without user input when the keychain holds the key and
    /// creates it on first launch.
    pub fn initialize(&self, db: &Db) -> Result<VaultStatus> {
        match Self::header(db)? {
            Some(header) if header.kdf.is_none() => {
                // A missing key must never be replaced: that would orphan every
                // stored secret.
                let kek = self.store.get(&header.id)?.ok_or(Error::VaultKeyLost)?;
                *self.slot() = Some(Self::unwrap_dek(&kek, &header)?);
            }
            Some(_) => {}
            None => {
                let id = uuid::Uuid::new_v4().to_string();
                let kek: Key = Zeroizing::new(random_bytes());
                if self.store.set(&id, &kek).is_ok() {
                    let dek: Key = Zeroizing::new(random_bytes());
                    let wrapped_dek = seal(&kek, WRAP_AAD, dek.as_ref())?;
                    Self::save_header(db, &Header { id, kdf: None, wrapped_dek })?;
                    *self.slot() = Some(dek);
                }
            }
        }
        self.status(db)
    }

    pub fn status(&self, db: &Db) -> Result<VaultStatus> {
        let mode = match Self::header(db)? {
            None => VaultMode::SetupRequired,
            Some(h) if h.kdf.is_some() => VaultMode::Password,
            Some(_) => VaultMode::Keychain,
        };
        Ok(VaultStatus { mode, unlocked: self.slot().is_some() })
    }

    pub fn unlock(&self, db: &Db, password: &str) -> Result<()> {
        let header = Self::header(db)?.ok_or(Error::VaultSetupRequired)?;
        let kdf = header.kdf.ok_or_else(|| Error::Invalid("no master password is set".into()))?;
        let dek = Self::unwrap_dek(&kdf.derive(password)?, &header)
            .map_err(|_| Error::WrongPassword)?;
        *self.slot() = Some(dek);
        Ok(())
    }

    /// Only meaningful with a master password; a keychain vault stays open.
    pub fn lock(&self, db: &Db) -> Result<()> {
        if self.status(db)?.mode == VaultMode::Password {
            *self.slot() = None;
        }
        Ok(())
    }

    /// Sets or changes the master password. `current` is required for changes.
    pub fn set_password(&self, db: &Db, current: Option<&str>, new: &str) -> Result<()> {
        if new.chars().count() < MIN_PASSWORD_CHARS {
            return Err(Error::Invalid(format!(
                "the master password needs at least {MIN_PASSWORD_CHARS} characters"
            )));
        }
        let dek = match self.status(db)?.mode {
            VaultMode::Password => {
                self.unlock(db, current.ok_or(Error::WrongPassword)?)?;
                self.key()?
            }
            VaultMode::Keychain => self.key()?,
            VaultMode::SetupRequired => Zeroizing::new(random_bytes()),
        };
        let id = Self::header(db)?
            .map_or_else(|| uuid::Uuid::new_v4().to_string(), |header| header.id);
        let kdf = Kdf::generate();
        let wrapped_dek = seal(&kdf.derive(new)?, WRAP_AAD, dek.as_ref())?;
        Self::save_header(db, &Header { id: id.clone(), kdf: Some(kdf), wrapped_dek })?;
        *self.slot() = Some(dek);
        // The old KEK no longer unwraps anything, so a failure here is harmless.
        let _ = self.store.delete(&id);
        Ok(())
    }

    /// Returns to keychain protection.
    pub fn remove_password(&self, db: &Db, current: &str) -> Result<()> {
        self.unlock(db, current)?;
        let id = Self::header(db)?.ok_or(Error::VaultSetupRequired)?.id;
        let dek = self.key()?;
        let kek: Key = Zeroizing::new(random_bytes());
        self.store.set(&id, &kek)?;
        let wrapped_dek = seal(&kek, WRAP_AAD, dek.as_ref())?;
        Self::save_header(db, &Header { id, kdf: None, wrapped_dek })
    }

    fn key(&self) -> Result<Key> {
        self.slot().clone().ok_or(Error::VaultLocked)
    }

    /// `context` ties the ciphertext to its record so it cannot be swapped.
    pub fn encrypt<T: Serialize>(&self, context: &str, value: &T) -> Result<Vec<u8>> {
        let plain = Zeroizing::new(serde_json::to_vec(value)?);
        seal(&self.key()?, context.as_bytes(), &plain)
    }

    pub fn decrypt<T: for<'de> Deserialize<'de>>(&self, context: &str, sealed: &[u8]) -> Result<T> {
        let plain = open(&self.key()?, context.as_bytes(), sealed)?;
        Ok(serde_json::from_slice(&plain)?)
    }
}

#[cfg(test)]
pub mod tests {
    use std::{collections::HashMap, sync::Arc};

    use super::*;

    #[derive(Clone, Default)]
    pub struct MemoryStore {
        pub keys: Arc<Mutex<HashMap<String, Key>>>,
        pub broken: bool,
    }

    impl KeyStore for MemoryStore {
        fn get(&self, id: &str) -> Result<Option<Key>> {
            Ok(self.keys.lock().unwrap().get(id).cloned())
        }
        fn set(&self, id: &str, key: &Key) -> Result<()> {
            if self.broken {
                return Err(Error::Keychain("broken".into()));
            }
            self.keys.lock().unwrap().insert(id.into(), key.clone());
            Ok(())
        }
        fn delete(&self, id: &str) -> Result<()> {
            self.keys.lock().unwrap().remove(id);
            Ok(())
        }
    }

    pub fn open_vault(db: &Db) -> Vault {
        let vault = Vault::new(Box::new(MemoryStore::default()));
        vault.initialize(db).unwrap();
        vault
    }

    #[test]
    fn keychain_vault_reopens_after_restart() {
        let (db, store) = (Db::in_memory(), MemoryStore::default());
        let first = Vault::new(Box::new(store.clone()));
        assert!(first.initialize(&db).unwrap().unlocked);
        let sealed = first.encrypt("a", &"hunter2").unwrap();

        let second = Vault::new(Box::new(store));
        second.initialize(&db).unwrap();
        assert_eq!(second.decrypt::<String>("a", &sealed).unwrap(), "hunter2");
    }

    #[test]
    fn databases_do_not_share_or_overwrite_keys() {
        let (first, second, store) =
            (Db::in_memory(), Db::in_memory(), MemoryStore::default());
        let vault = Vault::new(Box::new(store.clone()));
        vault.initialize(&first).unwrap();
        let sealed = vault.encrypt("a", &"hunter2").unwrap();
        Vault::new(Box::new(store.clone())).initialize(&second).unwrap();

        let reopened = Vault::new(Box::new(store));
        reopened.initialize(&first).unwrap();
        assert_eq!(reopened.decrypt::<String>("a", &sealed).unwrap(), "hunter2");
    }

    #[test]
    fn lost_keychain_key_is_reported_and_never_replaced() {
        let (db, store) = (Db::in_memory(), MemoryStore::default());
        Vault::new(Box::new(store.clone())).initialize(&db).unwrap();
        store.keys.lock().unwrap().clear();

        let result = Vault::new(Box::new(store.clone())).initialize(&db);
        assert!(matches!(result, Err(Error::VaultKeyLost)));
        assert!(store.keys.lock().unwrap().is_empty());
    }

    #[test]
    fn master_password_lifecycle_keeps_secrets_readable() {
        let (db, store) = (Db::in_memory(), MemoryStore::default());
        let vault = Vault::new(Box::new(store.clone()));
        vault.initialize(&db).unwrap();
        let sealed = vault.encrypt("a", &"hunter2").unwrap();

        vault.set_password(&db, None, "correct horse").unwrap();
        assert!(store.keys.lock().unwrap().is_empty(), "keychain copy must be removed");
        vault.lock(&db).unwrap();
        assert!(matches!(vault.decrypt::<String>("a", &sealed), Err(Error::VaultLocked)));
        assert!(matches!(vault.unlock(&db, "wrong"), Err(Error::WrongPassword)));
        vault.unlock(&db, "correct horse").unwrap();

        let denied = vault.set_password(&db, Some("wrong"), "battery staple");
        assert!(matches!(denied, Err(Error::WrongPassword)));
        vault.set_password(&db, Some("correct horse"), "battery staple").unwrap();
        vault.remove_password(&db, "battery staple").unwrap();

        let reopened = Vault::new(Box::new(store));
        assert_eq!(reopened.initialize(&db).unwrap().mode, VaultMode::Keychain);
        assert_eq!(reopened.decrypt::<String>("a", &sealed).unwrap(), "hunter2");
    }

    #[test]
    fn missing_keychain_requires_a_master_password() {
        let db = Db::in_memory();
        let vault = Vault::new(Box::new(MemoryStore { broken: true, ..Default::default() }));
        let status = vault.initialize(&db).unwrap();
        assert_eq!(status.mode, VaultMode::SetupRequired);
        assert!(!status.unlocked);
        assert!(vault.set_password(&db, None, "short").is_err());
        vault.set_password(&db, None, "long enough").unwrap();
        assert!(vault.status(&db).unwrap().unlocked);
    }

    #[test]
    fn ciphertext_is_bound_to_its_context_and_tamper_evident() {
        let db = Db::in_memory();
        let vault = open_vault(&db);
        let mut sealed = vault.encrypt("host:1", &"hunter2").unwrap();
        assert!(vault.decrypt::<String>("host:2", &sealed).is_err());
        *sealed.last_mut().unwrap() ^= 1;
        assert!(vault.decrypt::<String>("host:1", &sealed).is_err());
    }
}
