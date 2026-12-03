//! The parts of OpenSSH's `~/.ssh/config` that matter to a terminal: `Host` sections giving a host a
//! real name (`HostName`), a default `User` and `Port`, and `IdentityFile`s. As in OpenSSH, the first
//! value found for a setting wins, and identity files accumulate. `Match` sections, `Include` and
//! the rest are not supported and are ignored.

use std::path::{Path, PathBuf};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct HostConfig {
    pub host_name: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_files: Vec<PathBuf>,
}

/// What the config file says about `alias` (the name typed in the connection dialog).
pub fn lookup(text: &str, alias: &str, home: &Path) -> HostConfig {
    let mut out = HostConfig::default();
    let mut applies = true; // settings before the first Host line apply to every host
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = match line.split_once(|c: char| c.is_whitespace() || c == '=') {
            Some((k, v)) => (k.to_ascii_lowercase(), v.trim_start_matches(|c: char| c.is_whitespace() || c == '=').trim()),
            None => continue,
        };
        match key.as_str() {
            "host" => applies = host_matches(value, alias),
            "match" => applies = false,
            _ if !applies => {}
            "hostname" => {
                out.host_name.get_or_insert_with(|| unquote(value));
            }
            "user" => {
                out.user.get_or_insert_with(|| unquote(value));
            }
            "port" => {
                if out.port.is_none() {
                    out.port = unquote(value).parse().ok();
                }
            }
            "identityfile" => {
                let host = out.host_name.clone().unwrap_or_else(|| alias.to_string());
                let user = out.user.clone().unwrap_or_default();
                out.identity_files.push(expand(&unquote(value), home, &host, &user));
            }
            _ => {}
        }
    }
    out
}

fn unquote(v: &str) -> String {
    v.trim().trim_matches('"').to_string()
}

/// `~`, `%d` (home), `%h` (host), `%r`/`%u` (user) in an identity file path.
fn expand(path: &str, home: &Path, host: &str, user: &str) -> PathBuf {
    let path = path.replace("%d", &home.to_string_lossy()).replace("%h", host).replace("%r", user).replace("%u", user);
    match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => home.join(rest),
        None => PathBuf::from(path),
    }
}

/// A `Host` line: space-separated patterns with `*` and `?`; a `!` pattern excludes.
fn host_matches(patterns: &str, host: &str) -> bool {
    let mut matched = false;
    for p in patterns.split_whitespace() {
        match p.strip_prefix('!') {
            Some(neg) if glob(neg, host) => return false,
            Some(_) => {}
            None => matched |= glob(p, host),
        }
    }
    matched
}

fn glob(pattern: &str, text: &str) -> bool {
    fn go(p: &[u8], t: &[u8]) -> bool {
        match p.split_first() {
            None => t.is_empty(),
            Some((b'*', rest)) => (0..=t.len()).any(|i| go(rest, &t[i..])),
            Some((b'?', rest)) => !t.is_empty() && go(rest, &t[1..]),
            Some((c, rest)) => t.first().is_some_and(|x| x.eq_ignore_ascii_case(c)) && go(rest, &t[1..]),
        }
    }
    go(pattern.as_bytes(), text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "
# a comment
User fallback

Host vms vms.*
    HostName openvms.example.com
    User steve
    Port 2222
    IdentityFile ~/.ssh/vms_key

Host *.example.com !secret.example.com
    User corp
    IdentityFile \"~/.ssh/corp_key\"

Match host foo
    User ignored

Host *
    IdentityFile ~/.ssh/id_default
    Port 22
";

    fn home() -> PathBuf {
        PathBuf::from("/home/u")
    }

    #[test]
    fn an_alias_gets_its_real_name_user_port_and_keys() {
        let c = lookup(CONFIG, "vms", &home());
        assert_eq!(c.host_name.as_deref(), Some("openvms.example.com"));
        assert_eq!(c.user.as_deref(), Some("fallback"), "the first value found wins, and that is the global one");
        assert_eq!(c.port, Some(2222));
        assert_eq!(c.identity_files, [home().join(".ssh/vms_key"), home().join(".ssh/id_default")]);
    }

    #[test]
    fn patterns_wildcards_and_negation() {
        let c = lookup(CONFIG, "web.example.com", &home());
        assert_eq!(c.host_name, None);
        assert_eq!(c.identity_files, [home().join(".ssh/corp_key"), home().join(".ssh/id_default")]);
        let c = lookup(CONFIG, "secret.example.com", &home());
        assert_eq!(c.identity_files, [home().join(".ssh/id_default")], "the ! pattern excludes the host");
        assert_eq!(lookup(CONFIG, "other", &home()).port, Some(22));
        assert!(host_matches("VMS", "vms"), "host names are not case sensitive");
    }

    #[test]
    fn match_sections_are_ignored_and_equals_signs_work() {
        let c = lookup("Match host a\n  Port 1\nHost a\n  Port=2\n  User = bob\n", "a", &home());
        assert_eq!((c.port, c.user.as_deref()), (Some(2), Some("bob")));
    }

    #[test]
    fn an_empty_or_odd_file_is_harmless() {
        assert_eq!(lookup("", "h", &home()), HostConfig::default());
        assert_eq!(lookup("Port\nHost\nPort notanumber", "h", &home()), HostConfig::default());
    }
}
