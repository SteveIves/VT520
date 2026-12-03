//! Remembered SSH passwords, kept in the operating system's credential store and never in
//! `profiles.json`: Windows Credential Manager, the macOS Keychain, or the Secret Service on Linux
//! (GNOME Keyring, KWallet). The store is tied to the user's account, so a copied profiles file
//! carries no passwords and works everywhere; the profile just asks.
//!
//! A password is stored under the profile's id together with the user, host and port it was saved
//! for, and is only handed out for that same user, host and port. Editing the host of a profile, or an
//! id being reused after a delete that failed, therefore cannot send a password somewhere else.

use crate::profiles::Endpoint;
use serde::{Deserialize, Serialize};

const SERVICE: &str = "vt520";

/// Somewhere to keep secrets. The operating system's store in the app; a map in the tests.
pub trait SecretStore {
    /// `Ok(None)` means there is no such secret.
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    /// Deleting a secret that is not there is not an error.
    fn delete(&self, key: &str) -> Result<(), String>;
}

/// The operating system's credential store.
pub struct OsStore;

fn entry(key: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, key).map_err(explain)
}

fn explain(e: keyring::Error) -> String {
    match e {
        keyring::Error::NoDefaultStore => {
            format!("there is no credential store to keep passwords in ({})", store_name())
        }
        other => other.to_string(),
    }
}

impl SecretStore for OsStore {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        match entry(key)?.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(explain(e)),
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        entry(key)?.set_password(value).map_err(explain)
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        match entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(explain(e)),
        }
    }
}

/// What the store is called on this system, for messages.
pub fn store_name() -> &'static str {
    if cfg!(windows) {
        "Windows Credential Manager"
    } else if cfg!(target_os = "macos") {
        "the macOS Keychain"
    } else {
        "the Secret Service, as provided by GNOME Keyring or KWallet"
    }
}

fn key_for(profile: u64) -> String {
    format!("ssh-profile-{profile}")
}

/// What is stored: the password and where it may be sent.
#[derive(Serialize, Deserialize)]
struct Saved {
    user: String,
    host: String,
    port: String,
    password: String,
}

/// The user, host and port of an SSH profile as entered, which a password is tied to. Other kinds of
/// profile have no password.
fn destination(endpoint: &Endpoint) -> Option<(String, String, String)> {
    match endpoint {
        Endpoint::Ssh { user, host, port } => Some((user.trim().to_string(), host.trim().to_string(), port.trim().to_string())),
        _ => None,
    }
}

/// Remember `password` for the SSH profile `profile`.
pub fn save_password(store: &dyn SecretStore, profile: u64, endpoint: &Endpoint, password: &str) -> Result<(), String> {
    let (user, host, port) = destination(endpoint).ok_or("only SSH profiles have a password")?;
    let value = serde_json::to_string(&Saved { user, host, port, password: password.to_string() }).map_err(|e| e.to_string())?;
    store.set(&key_for(profile), &value)
}

/// The password remembered for `profile`, if there is one and it was saved for the profile's current
/// user, host and port. A store that cannot be read gives none: the user is asked instead.
pub fn load_password(store: &dyn SecretStore, profile: u64, endpoint: &Endpoint) -> Option<String> {
    let (user, host, port) = destination(endpoint)?;
    let saved: Saved = serde_json::from_str(&store.get(&key_for(profile)).ok()??).ok()?;
    (saved.user == user && saved.host == host && saved.port == port).then_some(saved.password)
}

/// Whether anything is remembered for `profile`, for whatever destination.
pub fn has_password(store: &dyn SecretStore, profile: u64) -> bool {
    matches!(store.get(&key_for(profile)), Ok(Some(_)))
}

pub fn clear_password(store: &dyn SecretStore, profile: u64) -> Result<(), String> {
    store.delete(&key_for(profile))
}

/// Give `to` the same remembered password as `from` (when a profile is copied).
pub fn copy_password(store: &dyn SecretStore, from: u64, to: u64) -> Result<(), String> {
    match store.get(&key_for(from))? {
        Some(value) => store.set(&key_for(to), &value),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// A store in memory.
    #[derive(Default)]
    struct MemoryStore(Mutex<HashMap<String, String>>);

    impl SecretStore for MemoryStore {
        fn get(&self, key: &str) -> Result<Option<String>, String> {
            Ok(self.0.lock().unwrap().get(key).cloned())
        }
        fn set(&self, key: &str, value: &str) -> Result<(), String> {
            self.0.lock().unwrap().insert(key.into(), value.into());
            Ok(())
        }
        fn delete(&self, key: &str) -> Result<(), String> {
            self.0.lock().unwrap().remove(key);
            Ok(())
        }
    }

    fn ssh(user: &str, host: &str, port: &str) -> Endpoint {
        Endpoint::Ssh { user: user.into(), host: host.into(), port: port.into() }
    }

    #[test]
    fn a_password_comes_back_for_the_same_destination_only() {
        let store = MemoryStore::default();
        let ep = ssh("steve", "vms.example", "22");
        assert_eq!(load_password(&store, 1, &ep), None);
        save_password(&store, 1, &ep, "hunter2").unwrap();
        assert!(has_password(&store, 1) && !has_password(&store, 2));
        assert_eq!(load_password(&store, 1, &ep).as_deref(), Some("hunter2"));
        assert_eq!(load_password(&store, 1, &ssh(" steve ", "vms.example ", "22")).as_deref(), Some("hunter2"), "surrounding spaces do not matter");
        for other in [ssh("root", "vms.example", "22"), ssh("steve", "evil.example", "22"), ssh("steve", "vms.example", "2222")] {
            assert_eq!(load_password(&store, 1, &other), None, "{other:?}");
        }
        assert_eq!(load_password(&store, 2, &ep), None, "another profile's password is not used");
    }

    #[test]
    fn only_ssh_profiles_have_passwords() {
        let store = MemoryStore::default();
        let telnet = Endpoint::Telnet { host: "h".into(), port: "23".into() };
        assert!(save_password(&store, 1, &telnet, "x").is_err());
        assert_eq!(load_password(&store, 1, &telnet), None);
    }

    #[test]
    fn clearing_and_copying() {
        let store = MemoryStore::default();
        let ep = ssh("u", "h", "22");
        save_password(&store, 1, &ep, "pw").unwrap();
        copy_password(&store, 1, 2).unwrap();
        assert_eq!(load_password(&store, 2, &ep).as_deref(), Some("pw"));
        clear_password(&store, 1).unwrap();
        assert_eq!(load_password(&store, 1, &ep), None);
        assert_eq!(load_password(&store, 2, &ep).as_deref(), Some("pw"), "the copy is separate");
        clear_password(&store, 1).unwrap();
        copy_password(&store, 1, 3).unwrap();
        assert!(!has_password(&store, 3), "copying nothing gives nothing");
    }

    #[test]
    fn unreadable_garbage_in_the_store_is_ignored() {
        let store = MemoryStore::default();
        store.set(&key_for(1), "not json").unwrap();
        assert_eq!(load_password(&store, 1, &ssh("u", "h", "22")), None);
    }

    /// Talks to the real credential store of whoever runs it, with a throwaway entry that is removed
    /// again, so it is not part of the normal run: `cargo test -p vt520 os_store -- --ignored`.
    #[test]
    #[ignore]
    fn os_store_round_trip() {
        let store = OsStore;
        let key = format!("vt520-test-{}", std::process::id());
        assert_eq!(store.get(&key).unwrap(), None);
        store.set(&key, "first").unwrap();
        store.set(&key, "second {\"with\": \"json\"}").unwrap();
        assert_eq!(store.get(&key).unwrap().as_deref(), Some("second {\"with\": \"json\"}"));
        store.delete(&key).unwrap();
        assert_eq!(store.get(&key).unwrap(), None);
        store.delete(&key).unwrap();
    }
}
