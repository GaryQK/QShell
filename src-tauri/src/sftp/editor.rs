//! Optimistic text editing. No unconditional overwrite or unlink-then-rename.
use super::{check_target, part_name, Remote, MAX_EDIT_BYTES};
use crate::{
    editor_history::hash,
    error::{Error, Result},
};
use russh_sftp::protocol::{FileAttributes, FileType, OpenFlags};
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Debug, Serialize)]
pub struct TextFile {
    pub text: String,
    pub revision: String,
    pub identity: String,
    #[serde(skip)]
    path: String,
    #[serde(skip)]
    attrs: FileAttributes,
}

impl Remote {
    pub async fn read_text(&self, path: &str) -> Result<TextFile> {
        check_target(path)?;
        let resolved = self
            .sftp
            .canonicalize(path)
            .await?
            .into_string()
            .map_err(|_| Error::Denied)?;
        check_target(&resolved)?;
        let file = self.sftp.open(resolved.as_str()).await?;
        let attrs = file.metadata().await?;
        let mut bytes = vec![];
        // Bound the read itself: some servers report zero or no size.
        file.take(MAX_EDIT_BYTES + 1)
            .read_to_end(&mut bytes)
            .await?;
        if bytes.len() as u64 > MAX_EDIT_BYTES {
            return Err(Error::TooLarge);
        }
        let text = String::from_utf8(bytes).map_err(|_| Error::NotText)?;
        if text.contains('\0') {
            return Err(Error::NotText);
        }
        // Never use mtime alone: SFTP timestamps can be missing or rounded to seconds.
        let identity = hash(&serde_json::to_vec(&(
            &self.connection.peer,
            path,
            &resolved,
        ))?);
        let revision = hash(&serde_json::to_vec(&(
            &identity,
            attrs.mtime,
            attrs.permissions,
            attrs.uid,
            attrs.gid,
            hash(text.as_bytes()),
        ))?);
        Ok(TextFile {
            text,
            revision,
            identity,
            path: resolved,
            attrs,
        })
    }

    pub async fn write_text(
        &self,
        path: &str,
        text: &str,
        expected: &str,
        before_commit: impl FnOnce(&TextFile) -> Result<()>,
    ) -> Result<String> {
        if text.len() as u64 > MAX_EDIT_BYTES {
            return Err(Error::TooLarge);
        }
        if text.contains('\0') {
            return Err(Error::NotText);
        }
        // Serialize this client's own editors, including aliases of one file.
        let _edit = self.edits.lock().await;
        let old = self.read_text(path).await?;
        if old.revision != expected {
            return Err(Error::Conflict);
        }
        if old.text == text {
            return Ok(old.revision);
        }
        // Replacement cannot safely preserve special permission bits.
        if old.attrs.file_type() != FileType::File
            || old.attrs.permissions.is_none_or(|m| m & 0o7000 != 0)
        {
            return Err(Error::Denied);
        }
        let part = part_name(&old.path);
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
        let private = FileAttributes {
            permissions: Some(0o600),
            ..FileAttributes::empty()
        };
        // Cleanup only starts after exclusive creation succeeded.
        let mut file = self
            .sftp
            .open_with_flags_and_attributes(part.as_str(), flags, private)
            .await?;
        let result = async {
            let meta = file.metadata().await?;
            if meta.permissions.is_none_or(|mode| mode & 0o077 != 0) {
                return Err(Error::Denied);
            }
            file.write_all(text.as_bytes()).await?;
            file.flush().await?;
            let current = self.read_text(path).await?;
            if current.revision != expected {
                return Err(Error::Conflict);
            }
            // Do not make a draft visible with the original file's mode
            // before the final check and optional encrypted capture succeed.
            before_commit(&current)?;
            if meta.uid != old.attrs.uid || meta.gid != old.attrs.gid {
                file.set_metadata(FileAttributes {
                    uid: old.attrs.uid,
                    gid: old.attrs.gid,
                    ..FileAttributes::empty()
                })
                .await?;
            }
            file.set_metadata(FileAttributes {
                permissions: old.attrs.permissions.map(|p| p & 0o777),
                ..FileAttributes::empty()
            })
            .await?;
            file.shutdown().await?;
            // Standard SFTP rename may refuse an existing destination. Never
            // delete the original to work around a missing POSIX extension.
            if !self
                .sftp
                .posix_rename(part.as_str(), old.path.as_str())
                .await?
            {
                self.sftp.rename(part.as_str(), old.path.as_str()).await?;
            }
            Ok::<_, Error>(())
        }
        .await;
        if let Err(error) = result {
            let _ = self.sftp.remove_file(part.as_str()).await;
            return Err(error);
        }
        let saved = self.read_text(path).await?;
        if saved.identity != old.identity || saved.text != text {
            return Err(Error::Conflict);
        }
        Ok(saved.revision)
    }
}
