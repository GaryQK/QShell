//! Explicit, read-only SSH directory browsing. Never feed shell paths to SFTP.

use super::{join, transfer::quote, Entry, Error, Listing, Result};
use crate::ssh::client::Connection;
use russh::ChannelMsg;
use std::time::Duration;
use tokio::time::timeout;

// Shell builtins only. NUL framing preserves spaces, tabs, quotes and newlines.
const LIST: &str = r#"
[ -r . ] && [ -x . ] || exit 1
printf '\000QShell\000%s\000' "$PWD"
for f in ./* ./.[!.]* ./..?*; do
    if [ -L "$f" ]; then
        if [ -d "$f" ]; then type=D; else type=L; fi
    elif [ -d "$f" ]; then type=d
    elif [ -e "$f" ]; then type=f
    else continue
    fi
    printf '%s%s\000' "$type" "${f#./}"
done
exit 0
"#;

/// List names and entry types in the shell namespace, not the SFTP jail.
/// Resolve the physical directory on the server and use its PWD for child paths.
pub async fn list(connection: &Connection, path: &str) -> Result<Listing> {
    let cd = if path.is_empty() {
        "cd -P \"$HOME\" 2>/dev/null || cd -P /".to_owned()
    } else {
        if !path.starts_with('/') || path.contains('\0') {
            return Err(Error::SshBrowse);
        }
        format!("cd -P {}", quote(path))
    };
    let command = format!("unset CDPATH; {cd} || exit 1\n{LIST}");
    timeout(Duration::from_secs(15), async {
        let mut channel = connection.open_session().await?;
        channel.exec(true, command).await?;
        channel.eof().await?;
        let mut output = Vec::new();
        let mut ok = false;
        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => {
                    if output.len() + data.len() > 16 * 1024 * 1024 {
                        let _ = channel.close().await;
                        return Err(Error::SshBrowse);
                    }
                    output.extend_from_slice(&data);
                }
                ChannelMsg::ExitStatus { exit_status } => ok = exit_status == 0,
                ChannelMsg::Failure => return Err(Error::SshBrowse),
                _ => {}
            }
        }
        if !ok {
            return Err(Error::SshBrowse);
        }
        parse(&output)
    })
    .await
    .map_err(|_| Error::SshBrowse)?
}

/// Require a complete final record. For non-UTF-8 names the display string
/// is lossy, so mark it unusable rather than navigating to a different path.
fn parse(output: &[u8]) -> Result<Listing> {
    let output = output.strip_suffix(&[0]).ok_or(Error::SshBrowse)?;
    let mut fields = output.split(|&b| b == 0);
    // Ignore login banners before the initial NUL.
    fields.next();
    if fields.next() != Some(b"QShell".as_slice()) {
        return Err(Error::SshBrowse);
    }
    let path = std::str::from_utf8(fields.next().ok_or(Error::SshBrowse)?)
        .map_err(|_| Error::SshBrowse)?;
    if !path.starts_with('/') {
        return Err(Error::SshBrowse);
    }
    let mut entries = Vec::new();
    for record in fields {
        let (&kind, raw) = record.split_first().ok_or(Error::SshBrowse)?;
        let name = String::from_utf8_lossy(raw);
        if !matches!(kind, b'd' | b'f' | b'D' | b'L') || super::check_name(&name).is_err() {
            return Err(Error::SshBrowse);
        }
        entries.push(Entry {
            path: join(path, &name),
            name: name.into_owned(),
            unreadable: std::str::from_utf8(raw).is_err(),
            is_link: matches!(kind, b'D' | b'L'),
            is_dir: matches!(kind, b'D' | b'd'),
            size: 0,
            modified: None,
            mode: None,
            owner: String::new(),
            group: String::new(),
        });
    }
    entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
    Ok(Listing { path: path.to_owned(), entries })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_listing_preserves_names_and_rejects_malformed_records() {
        let listing = parse(b"banner\n\0QShell\0/\0fquote'\n\0Dlink\0f\xff\0").unwrap();
        assert!(listing.entries[0].is_dir && listing.entries[0].is_link);
        assert_eq!(listing.entries[1].path, "/quote'\n");
        assert!(listing.entries[2].unreadable);
        assert!(parse(b"\0QShell\0/\0").unwrap().entries.is_empty());
        assert!(parse(b"\0QShell\0/\0d..\0").is_err());
        assert!(parse(b"\0QShell\0/\0fpartial").is_err());
        assert!(parse(b"\0QShell\0/\0dfoo/bar\0").is_err());
    }
}
