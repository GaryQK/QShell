//! Work in SFTP coordinates even on a chrooted NAS. No shell commands or sudo.
use super::{
    check_name, check_target, file_name, join, part_name, Error, FileType, OpenFlags, Remote,
    Result,
};
use std::io::{Read, Write};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const LIMIT: usize = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;
type Tree = Vec<(String, Option<Vec<u8>>)>;
fn invalid() -> Error {
    Error::Invalid(
        "Unsupported link, unsafe name, or archive limit exceeded (64 MiB / 4096 entries)".into(),
    )
}

// Parse before creating anything. Never pass an archive path to the local filesystem.
fn unpack(bytes: Vec<u8>) -> Result<Tree> {
    let mut data = vec![];
    flate2::read::GzDecoder::new(&bytes[..])
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut data)?;
    if data.len() > LIMIT {
        return Err(invalid());
    }
    let mut tree = vec![];
    let mut names = std::collections::HashSet::new();
    let mut remaining = LIMIT;
    for entry in tar::Archive::new(&data[..]).entries()? {
        let mut item = entry?;
        let name = String::from_utf8(item.path_bytes().to_vec()).map_err(|_| invalid())?;
        let name = name.trim_end_matches('/');
        let name = name.strip_prefix("./").unwrap_or(name);
        let kind = item.header().entry_type();
        if name == "." && kind.is_dir() {
            continue;
        }
        if name.contains(['\\', ':'])
            || name.len() > 4096
            || name.split('/').count() > 64
            || tree.len() >= MAX_ENTRIES
            || !names.insert(name.to_owned())
        {
            return Err(invalid());
        }
        for part in name.split('/') {
            check_name(part)?;
        }
        let contents = if kind.is_file() {
            let mut buf = vec![];
            if item.size() > remaining as u64 {
                return Err(invalid());
            }
            item.by_ref()
                .take(remaining as u64 + 1)
                .read_to_end(&mut buf)?;
            remaining = remaining.checked_sub(buf.len()).ok_or_else(invalid)?;
            Some(buf)
        } else if kind.is_dir() {
            None
        } else {
            return Err(invalid());
        };
        tree.push((name.to_owned(), contents));
    }
    if tree.is_empty() {
        return Err(invalid());
    }
    Ok(tree)
}
fn pack(entries: Tree) -> Result<Vec<u8>> {
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    for (name, data) in entries {
        // Backslashes are legitimate in SFTP names, but path separators on Windows.
        if name.contains(['\\', ':']) {
            return Err(invalid());
        }
        let mut header = tar::Header::new_gnu();
        header.set_mode(if data.is_some() { 0o600 } else { 0o700 });
        if data.is_none() {
            header.set_entry_type(tar::EntryType::Directory);
        }
        let body = data.unwrap_or_default();
        header.set_size(body.len() as u64);
        tar.append_data(&mut header, name, &body[..])?;
    }
    let mut gz = tar.into_inner()?;
    gz.flush()?;
    let archive = gz.finish()?;
    // ISIZE counts tar headers and padding too. Our own inputs are bounded well below 4 GiB.
    let isize = u32::from_le_bytes(archive.last_chunk::<4>().copied().ok_or_else(invalid)?);
    if isize as usize > LIMIT || archive.len() > LIMIT {
        return Err(invalid());
    }
    Ok(archive)
}

impl Remote {
    pub(super) async fn vacant(&self, path: &str) -> Result<()> {
        match self.sftp.symlink_metadata(path).await.map_err(Error::from) {
            Err(Error::NotFound(_)) => Ok(()),
            Err(e) => Err(e),
            Ok(_) => Err(Error::Exists(file_name(path).into())),
        }
    }
    async fn put_new(&self, path: &str, data: &[u8]) -> Result<()> {
        let mut out = self
            .sftp
            .open_with_flags(
                path,
                OpenFlags::EXCLUDE | OpenFlags::WRITE | OpenFlags::CREATE,
            )
            .await?;
        out.write_all(data).await?;
        out.shutdown().await?;
        Ok(())
    }
    async fn bounded(&self, path: &str, budget: usize) -> Result<Vec<u8>> {
        let mut data = vec![];
        self.sftp
            .open(path)
            .await?
            .take((budget + 1) as u64)
            .read_to_end(&mut data)
            .await?;
        if data.len() > budget {
            return Err(invalid());
        }
        Ok(data)
    }
    async fn extract(&self, path: &str, root: &str) -> Result<()> {
        let data = self.bounded(path, LIMIT).await?;
        let entries = tokio::task::spawn_blocking(move || unpack(data))
            .await
            .map_err(|_| invalid())??;
        self.sftp.create_dir(root).await?;
        let mut made = std::collections::HashSet::new();
        for (name, data) in entries {
            let mut dir = root.to_owned();
            let mut parts = name.split('/').peekable();
            while let Some(part) = parts.next() {
                dir = join(&dir, part);
                if parts.peek().is_none() && data.is_some() {
                    break;
                }
                if made.insert(dir.clone()) {
                    self.sftp.create_dir(dir.as_str()).await?;
                }
            }
            if let Some(data) = data {
                self.put_new(&dir, &data).await?;
            }
        }
        Ok(())
    }
    pub async fn action(&self, paths: &[String], dir: &str, action: &str) -> Result<()> {
        let first = paths.first().ok_or_else(invalid)?;
        if !dir.starts_with('/') || dir.contains('\0') || dir.split('/').any(|x| x == "..") {
            return Err(invalid());
        }
        let dir = self
            .sftp
            .canonicalize(dir)
            .await?
            .to_str()
            .map_err(|_| invalid())?
            .to_owned();
        let mut pending = vec![];
        for path in paths {
            check_target(path)?;
            let name = file_name(path);
            check_name(name)?;
            let meta = self.sftp.symlink_metadata(path.as_str()).await?;
            if !matches!(meta.file_type(), FileType::Dir | FileType::File) {
                return Err(invalid());
            }
            let src = self
                .sftp
                .canonicalize(path.as_str())
                .await?
                .to_str()
                .map_err(|_| invalid())?
                .to_owned();
            if meta.is_dir() && (dir == src || dir.starts_with(&format!("{src}/"))) {
                return Err(invalid());
            }
            if action == "copy" || action == "move" {
                self.vacant(&join(&dir, name)).await?;
            }
            pending.push((src, name.to_owned()));
        }
        if action == "extract" && paths.len() == 1 {
            let root = join(&dir, &format!("{}.unpacked", file_name(first)));
            self.vacant(&root).await?;
            return self.extract(first, &root).await;
        }
        if !matches!(action, "copy" | "move" | "pack") {
            return Err(invalid());
        }
        let mut tree = vec![];
        let mut budget = LIMIT;
        let mut count = 0;
        while let Some((path, name)) = pending.pop() {
            count += 1;
            if count > MAX_ENTRIES || name.len() > 4096 || name.split('/').count() > 64 {
                return Err(invalid());
            }
            let dest = join(&dir, &name);
            if action == "move" {
                self.sftp.rename(path, dest).await?;
                continue;
            }
            match self.sftp.symlink_metadata(path.as_str()).await?.file_type() {
                FileType::Dir => {
                    if action == "pack" {
                        tree.push((name.clone(), None));
                    } else {
                        self.sftp.create_dir(dest).await?;
                    }
                    for child in self.sftp.read_dir(path.as_str()).await? {
                        let raw = child.file_name();
                        let child = raw.to_str().map_err(|_| invalid())?;
                        if matches!(child, "." | "..") {
                            continue;
                        }
                        check_name(child)?;
                        pending.push((join(&path, child), join(&name, child)));
                    }
                }
                FileType::File if action == "pack" => {
                    let buf = self.bounded(&path, budget).await?;
                    budget = budget
                        .checked_sub(buf.len().div_ceil(512) * 512 + 512)
                        .ok_or_else(invalid)?;
                    tree.push((name, Some(buf)));
                }
                FileType::File => {
                    let mut input = self.sftp.open(path).await?;
                    let temp = part_name(&dest);
                    let mut output = self
                        .sftp
                        .open_with_flags(
                            temp.as_str(),
                            OpenFlags::EXCLUDE | OpenFlags::WRITE | OpenFlags::CREATE,
                        )
                        .await?;
                    let result = async {
                        tokio::io::copy(&mut input, &mut output).await?;
                        output.shutdown().await?;
                        self.vacant(&dest).await?;
                        self.sftp.rename(temp.as_str(), dest).await?;
                        Ok::<_, Error>(())
                    }
                    .await;
                    if result.is_err() {
                        let _ = self.sftp.remove_file(temp).await;
                    }
                    result?;
                }
                _ => return Err(invalid()),
            }
        }
        if action == "pack" {
            let archive = join(&dir, &format!("{}.tar.gz", file_name(first)));
            let data = tokio::task::spawn_blocking(move || pack(tree))
                .await
                .map_err(|_| invalid())??;
            self.put_new(&archive, &data).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_round_trip() {
        let files = vec![
            ("folder".into(), None),
            ("folder/hello world".into(), Some(b"text".to_vec())),
        ];
        assert_eq!(unpack(pack(files.clone()).unwrap()).unwrap(), files);
        assert!(unpack(vec![1, 2]).is_err());
    }
}
