//! Reads the parts of an OpenSSH client config that map onto saved hosts.

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigHost {
    pub alias: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedConfig {
    pub hosts: Vec<ConfigHost>,
    /// Directives that affect connections but were not applied.
    pub skipped: Vec<String>,
}

struct Block {
    patterns: Vec<String>,
    options: Vec<(String, String)>,
}

/// Splits `Key value`, `Key=value` and `Key "quoted value"`.
fn split_line(line: &str) -> Option<(String, Vec<String>)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let end = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let key = line[..end].to_ascii_lowercase();
    let rest = line[end..].trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim();

    let (mut args, mut current, mut quoted, mut started) = (vec![], String::new(), false, false);
    for c in rest.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '#' if !quoted && !started => break,
            c if c.is_whitespace() && !quoted => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        args.push(current);
    }
    (!args.is_empty()).then_some((key, args))
}

fn glob(pattern: &[u8], text: &[u8]) -> bool {
    match pattern.first() {
        None => text.is_empty(),
        Some(b'*') => {
            glob(&pattern[1..], text) || (!text.is_empty() && glob(pattern, &text[1..]))
        }
        Some(b'?') => !text.is_empty() && glob(&pattern[1..], &text[1..]),
        Some(c) => text.first() == Some(c) && glob(&pattern[1..], &text[1..]),
    }
}

fn matches(patterns: &[String], alias: &str) -> bool {
    let mut matched = false;
    for pattern in patterns {
        if let Some(negated) = pattern.strip_prefix('!') {
            if glob(negated.as_bytes(), alias.as_bytes()) {
                return false;
            }
        } else if glob(pattern.as_bytes(), alias.as_bytes()) {
            matched = true;
        }
    }
    matched
}

pub fn parse(text: &str) -> ParsedConfig {
    let mut blocks = vec![Block { patterns: vec!["*".into()], options: vec![] }];
    let mut skipped: Vec<String> = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let Some((key, args)) = split_line(line) else { continue };
        match key.as_str() {
            "host" => blocks.push(Block { patterns: args, options: vec![] }),
            "match" | "include" => {
                skipped.push(line.trim().to_owned());
                if key == "match" {
                    // Its options are conditional, so collect them where
                    // nothing can match.
                    blocks.push(Block { patterns: vec![], options: vec![] });
                }
            }
            "proxycommand" => {
                if !args[0].eq_ignore_ascii_case("none") {
                    skipped.push(line.trim().to_owned());
                }
            }
            _ => {
                if let Some(block) = blocks.last_mut() {
                    block.options.push((key, args.join(" ")));
                }
            }
        }
    }

    let mut hosts: Vec<ConfigHost> = Vec::new();
    for alias in blocks.iter().flat_map(|b| &b.patterns) {
        if alias.contains(['*', '?', '!']) || hosts.iter().any(|h| &h.alias == alias) {
            continue;
        }
        // OpenSSH uses the first value obtained for each option.
        let option = |name: &str| {
            blocks
                .iter()
                .filter(|b| matches(&b.patterns, alias))
                .flat_map(|b| &b.options)
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        let not_none = |v: &String| !v.eq_ignore_ascii_case("none");
        hosts.push(ConfigHost {
            alias: alias.clone(),
            address: option("hostname").map_or_else(|| alias.clone(), |h| h.replace("%h", alias)),
            port: option("port").and_then(|p| p.parse().ok()).unwrap_or(22),
            username: option("user").unwrap_or_default(),
            identity_file: option("identityfile").filter(not_none),
            proxy_jump: option("proxyjump").filter(not_none),
        });
    }
    ParsedConfig { hosts, skipped }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_value_wins_and_wildcards_supply_defaults() {
        let parsed = parse(
            "Host web\n  HostName 10.0.0.5\n  Port=2222\n  IdentityFile \"~/my keys/id\"\n\
             Host db web2 # two aliases\n  User postgres\n  ProxyJump web\n\
             Host *\n  User root\n  Port 22\n",
        );
        let [web, db, web2] = &parsed.hosts[..] else { panic!("{:?}", parsed.hosts) };
        assert_eq!((web.address.as_str(), web.port, web.username.as_str()), ("10.0.0.5", 2222, "root"));
        assert_eq!(web.identity_file.as_deref(), Some("~/my keys/id"));
        assert_eq!((db.address.as_str(), db.username.as_str()), ("db", "postgres"));
        assert_eq!(web2.proxy_jump.as_deref(), Some("web"));
    }

    #[test]
    fn negated_patterns_do_not_apply() {
        let parsed = parse("Host a b\n Port 1\nHost * !b\n User x\n");
        assert_eq!(parsed.hosts[0].username, "x");
        assert_eq!(parsed.hosts[1].username, "");
    }

    #[test]
    fn conditional_directives_are_reported_not_applied() {
        let parsed = parse("Include extra\nHost a\n Port 5\nMatch user bob\n Port 9\n User bob\n");
        assert_eq!(parsed.hosts.len(), 1);
        assert_eq!((parsed.hosts[0].port, parsed.hosts[0].username.as_str()), (5, ""));
        assert_eq!(parsed.skipped, ["Include extra", "Match user bob"]);
    }
}
