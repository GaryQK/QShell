//! Compose labels describe paths in the SSH host namespace, not the SFTP jail.
//! Treat the labels as untrusted data. Editing never needs an elevated shell.
use crate::{
    docker,
    error::{Error, Result},
    ops,
    sftp::transfer::quote,
    ssh::client::Connection,
};
use crate::editor_history::{hash, Archive};
use serde::{Deserialize, Serialize};

const LIMIT: usize = 128 * 1024;

#[derive(Deserialize, Serialize)]
pub struct Document {
    pub name: String,
    pub directory: String,
    pub files: Vec<String>,
    pub path: String,
}

#[derive(Serialize)]
pub struct Snapshot {
    pub text: String,
    pub revision: String,
}

pub fn valid_name(name: &str) -> bool {
    name.len() <= 80
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

pub fn directory_check(directory: &str) -> Result<String> {
    let dir = directory.trim_end_matches('/');
    if !dir.starts_with('/')
        || dir.chars().any(char::is_control)
        || dir[1..].split('/').any(|p| matches!(p, "" | "." | ".."))
    {
        return Err(Error::Invalid("Invalid Compose SSH directory".into()));
    }
    Ok(format!(
        "set -e\ndir={}\ncd -P \"$dir\" && test \"$(pwd -P)\" = \"$dir\" || exit 42\n",
        quote(dir)
    ))
}

impl Document {
    // Restrict every override, not just the one being edited. Do not follow
    // symlinks or silently guess the location of relative configuration files.
    fn prelude(&self) -> Result<String> {
        let dir = self.directory.trim_end_matches('/');
        if !valid_name(&self.name) || self.files.len() > 16 || !self.files.contains(&self.path) {
            return Err(Error::Invalid(
                "Invalid Compose project or SSH directory".into(),
            ));
        }
        let mut script = directory_check(dir)?;
        for (i, path) in self.files.iter().enumerate() {
            if path.chars().any(char::is_control)
                || path.rsplit_once('/').map(|p| p.0) != Some(dir)
                || !(path.ends_with(".yml") || path.ends_with(".yaml"))
                || self.files[..i].contains(path)
            {
                return Err(Error::Invalid(
                    "Expected unique YAML files in the Compose project directory".into(),
                ));
            }
            script.push_str(&format!(
                "f={}\ntest -f \"$f\" && test ! -L \"$f\" && test -r \"$f\" || exit 42\n",
                quote(path)
            ));
        }
        script.push_str(&format!("file={}\n", quote(&self.path)));
        Ok(script)
    }

    /// Never let labels select a default project, inject CLI options or cause
    /// Compose to search parent directories for configuration, especially under sudo.
    pub fn command(&self, action: &str) -> Result<String> {
        let prelude = self.prelude()?;
        let mut cli = format!(
            "$COMPOSE -p {} --project-directory {}",
            quote(&self.name),
            quote(&self.directory)
        );
        for file in &self.files {
            cli.push_str(&format!(" -f {}", quote(file)));
        }
        // Keep both phases on the same SSH connection. Do not deploy after a
        // failed pull, and never request orphan or volume removal.
        let steps: &[&str] = match action {
            "validate" => &["config -q"],
            "up" => &["config -q", "up -d"],
            "pull" => &["pull"],
            "update" => &["config -q", "pull", "up -d"],
            "recreate" => &["config -q", "up -d --force-recreate"],
            "down" => &["down"],
            "restart" => &["restart"],
            _ => return Err(Error::Invalid("unsupported Compose action".into())),
        };
        let commands = steps
            .iter()
            .map(|step| format!("{cli} {step} 2>&1"))
            .collect::<Vec<_>>()
            .join(" && ");
        Ok(format!("{prelude}{commands}"))
    }

    fn validation(&self) -> Result<String> {
        let mut cmd = format!(
            "$COMPOSE -p {} --project-directory {}",
            quote(&self.name),
            quote(&self.directory)
        );
        for path in &self.files {
            cmd.push_str(" -f ");
            if path == &self.path {
                cmd.push('-');
            } else {
                cmd.push_str(&quote(path));
            }
        }
        Ok(docker::script(&format!(
            "{}{cmd} config -q",
            self.prelude()?
        )))
    }

    pub async fn read(&self, connection: &Connection) -> Result<Snapshot> {
        let cmd = format!("{}head -c {} \"$file\"", self.prelude()?, LIMIT + 1);
        let out = connection.exec(&cmd).await?;
        if out.code != Some(0) {
            return Err(Error::Denied);
        }
        if out.stdout.len() > LIMIT {
            return Err(Error::Invalid("Compose YAML exceeds 128 KiB".into()));
        }
        if out.stdout.contains(&0) {
            return Err(Error::NotText);
        }
        let text = String::from_utf8(out.stdout).map_err(|_| Error::NotText)?;
        // A reconnect to a different machine invalidates the editor even if
        // that machine has an identical copy of the file.
        let revision = hash(&serde_json::to_vec(&(&connection.peer, self, &text))?);
        Ok(Snapshot { text, revision })
    }

    pub async fn check_or_save(
        &self,
        connection: &Connection,
        yaml: &str,
        revision: &str,
        save: bool,
        archive: Option<&Archive<'_>>,
    ) -> Result<String> {
        if yaml.len() > LIMIT || yaml.trim().is_empty() || yaml.contains('\0') {
            return Err(Error::Invalid(
                "Expected nonempty Compose YAML (128 KiB max)".into(),
            ));
        }
        let before = self.read(connection).await?;
        if before.revision != revision {
            return Err(Error::Conflict);
        }
        ops::checked(
            connection
                .exec_with(&self.validation()?, yaml.as_bytes())
                .await?,
        )?;
        if !save {
            return Ok(before.revision);
        }
        // Persist a recovery point before the SSH write, not afterwards. If
        // publishing fails or the channel drops, retain that recovery point.
        if let Some(archive) = archive {
            if before.text != yaml {
                archive.capture(&before.text)?;
            }
        }
        // Check both the original and the staged bytes just before publishing.
        // Only replace files owned and writable by this account, without changing
        // the POSIX group or mode. Keep YAML (which can contain secrets) off argv.
        let command = format!(
            "{}old={}\nnew={}\n{REPLACE}",
            self.prelude()?,
            hash(before.text.as_bytes()),
            hash(yaml.as_bytes())
        );
        let out = connection.exec_with(&command, yaml.as_bytes()).await?;
        match out.code {
            Some(0) => Ok(hash(&serde_json::to_vec(&(&connection.peer, self, yaml))?)),
            Some(41) => Err(Error::Conflict),
            Some(42) => Err(Error::Denied),
            _ => Err(Error::Command(
                String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            )),
        }
    }
}

const REPLACE: &str = r#"umask 077
test -w "$file" && test "$(stat -c %u "$file")" = "$(id -u)" && test "$(stat -c %h "$file")" = 1 || exit 42
mode=$(stat -c %a "$file")
test "$mode" -le 777 || exit 42
group=$(stat -c %g "$file")
tmp=$(mktemp .qshell-compose.XXXXXXXX)
trap 'rm -f "$tmp"' EXIT
cat > "$tmp"
sum=$(sha256sum < "$tmp")
test "${sum%% *}" = "$new" || exit 41
if command -v flock >/dev/null 2>&1; then exec 9<.; flock -xn 9 || exit 41; fi
if test "$(stat -c %g "$tmp")" != "$group"; then chgrp "$group" "$tmp"; fi
chmod "$mode" "$tmp"
test -f "$file" && test ! -L "$file" || exit 41
sum=$(sha256sum < "$file")
test "${sum%% *}" = "$old" || exit 41
mv -f "$tmp" "$file"
"#;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_commands_are_fixed_and_keep_override_order() {
        let mut doc = Document {
            name: "demo".into(),
            directory: "/a".into(),
            files: vec!["/a/base.yml".into(), "/a/site.yaml".into()],
            path: "/a/base.yml".into(),
        };
        let update = doc.command("update").unwrap();
        assert_eq!(
            update
                .matches(" -f '/a/base.yml' -f '/a/site.yaml'")
                .count(),
            3
        );
        assert!(update.contains(" config -q 2>&1 && "));
        assert!(update.contains(" pull 2>&1 && "));
        assert!(update.ends_with(" up -d 2>&1"));
        assert!(doc
            .command("recreate")
            .unwrap()
            .ends_with(" up -d --force-recreate 2>&1"));
        assert!(doc.command("down -v").is_err());
        doc.files.push("/other/override.yml".into());
        assert!(doc.command("restart").is_err());
        doc.files.clear();
        assert!(doc.command("up").is_err());
    }

    #[test]
    fn only_absolute_project_yaml_is_accepted() {
        let mut d = Document {
            name: "demo".into(),
            directory: "/tmp/demo".into(),
            files: vec![],
            path: String::new(),
        };
        for path in [
            "../file.yaml",
            "/tmp/demo/../other.yml",
            "/tmp/demo/a.txt",
            "/tmp/demo/a\n.yml",
            "/tmp/demo-2/a.yml",
        ] {
            d.path = path.into();
            d.files = vec![path.into()];
            assert!(d.prelude().is_err());
        }
        d.path = "/tmp/demo/it's.yml".into();
        d.files = vec![d.path.clone(), "/tmp/demo/dev.yaml".into()];
        assert!(d
            .validation()
            .unwrap()
            .contains("-f - -f '/tmp/demo/dev.yaml' config -q"));
        d.files.push(d.path.clone());
        assert!(d.prelude().is_err());
    }
}
