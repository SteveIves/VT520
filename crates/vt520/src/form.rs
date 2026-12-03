//! The "New connection" form and its remembered values. Every connection type keeps its own last
//! used settings, saved when you connect, until saved connection lists exist. The file always lists
//! every type, with defaults for the ones not used yet.

use crate::transport::Target;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Ssh,
    Telnet,
    Serial,
    Local,
}

/// Ports and baud rates are text so a half-typed value can be shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ssh {
    pub user: String,
    pub host: String,
    pub port: String,
}

impl Default for Ssh {
    fn default() -> Self {
        Ssh { user: String::new(), host: String::new(), port: "22".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Telnet {
    pub host: String,
    pub port: String,
}

impl Default for Telnet {
    fn default() -> Self {
        Telnet { host: String::new(), port: "23".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Serial {
    pub port: String,
    pub baud: String,
}

impl Default for Serial {
    fn default() -> Self {
        Serial { port: "COM1".into(), baud: "9600".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Local {
    /// Empty means the default shell.
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Form {
    /// The connection type that was selected last.
    pub kind: Kind,
    pub ssh: Ssh,
    pub telnet: Telnet,
    pub serial: Serial,
    pub local: Local,
    #[serde(skip)]
    pub error: Option<String>,
}

impl Form {
    /// The remembered form, or the defaults if there is none or it cannot be read.
    pub fn load(path: &Path) -> Form {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self).unwrap_or_default())
    }

    /// What to connect to, or what is wrong with the entries.
    pub fn target(&self) -> Result<Target, String> {
        let port = |text: &str, default: u16| -> Result<u16, String> {
            let p = text.trim();
            if p.is_empty() {
                Ok(default)
            } else {
                p.parse().map_err(|_| "the port must be a number from 1 to 65535".to_string())
            }
        };
        match self.kind {
            Kind::Local => Ok(Target::Local { command: self.local.command.trim().to_string() }),
            Kind::Telnet if self.telnet.host.trim().is_empty() => Err("enter a host name".into()),
            Kind::Telnet => Ok(Target::Telnet { host: self.telnet.host.trim().into(), port: port(&self.telnet.port, 23)? }),
            Kind::Ssh if self.ssh.host.trim().is_empty() => Err("enter a host name".into()),
            Kind::Ssh => Ok(Target::Ssh {
                user: self.ssh.user.trim().into(),
                host: self.ssh.host.trim().into(),
                port: port(&self.ssh.port, 22)?,
            }),
            Kind::Serial => Ok(Target::Serial {
                port: self.serial.port.trim().into(),
                baud: self.serial.baud.trim().parse().map_err(|_| "the baud rate must be a number".to_string())?,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_have_the_standard_ports() {
        let mut f = Form::default();
        assert_eq!((f.ssh.port.as_str(), f.telnet.port.as_str()), ("22", "23"));
        f.ssh.host = "example.com".into();
        assert_eq!(f.target().unwrap(), Target::Ssh { user: String::new(), host: "example.com".into(), port: 22 });
    }

    #[test]
    fn each_type_keeps_its_own_settings() {
        let mut f = Form::default();
        f.ssh.host = "vms.example".into();
        f.ssh.user = "steve".into();
        f.telnet.host = "old.example".into();
        f.telnet.port = "2323".into();
        f.kind = Kind::Telnet;
        assert_eq!(f.target().unwrap(), Target::Telnet { host: "old.example".into(), port: 2323 });
        f.kind = Kind::Ssh;
        assert_eq!(f.target().unwrap(), Target::Ssh { user: "steve".into(), host: "vms.example".into(), port: 22 });
        f.kind = Kind::Local;
        f.local.command = "cmd.exe /k".into();
        assert_eq!(f.target().unwrap(), Target::Local { command: "cmd.exe /k".into() });
    }

    #[test]
    fn bad_entries_are_explained() {
        let mut f = Form::default();
        assert!(f.target().is_err(), "no host");
        f.ssh.host = "h".into();
        f.ssh.port = "99999".into();
        assert!(f.target().unwrap_err().contains("port"));
        f.kind = Kind::Serial;
        f.serial.baud = "fast".into();
        assert!(f.target().unwrap_err().contains("baud"));
    }

    #[test]
    fn the_first_file_lists_every_type_with_its_defaults() {
        let dir = std::env::temp_dir().join(format!("vt520-form-first-{}", std::process::id()));
        let path = dir.join("connections.json");
        Form::default().save(&path).unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["kind"], "ssh");
        assert_eq!(v["ssh"], serde_json::json!({"user": "", "host": "", "port": "22"}));
        assert_eq!(v["telnet"], serde_json::json!({"host": "", "port": "23"}), "Telnet has no user name");
        assert_eq!(v["serial"], serde_json::json!({"port": "COM1", "baud": "9600"}));
        assert_eq!(v["local"], serde_json::json!({"command": ""}));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_form_comes_back_and_bad_files_fall_back_to_defaults() {
        let dir = std::env::temp_dir().join(format!("vt520-form-test-{}", std::process::id()));
        let path = dir.join("connections.json");
        assert_eq!(Form::load(&path), Form::default());
        let mut f = Form::default();
        f.kind = Kind::Serial;
        f.serial.port = "COM7".into();
        f.serial.baud = "19200".into();
        f.ssh.user = "me".into();
        f.ssh.host = "host".into();
        f.error = Some("not saved".into());
        f.save(&path).unwrap();
        let back = Form::load(&path);
        assert_eq!(back.kind, Kind::Serial);
        assert_eq!((back.serial.port.as_str(), back.serial.baud.as_str()), ("COM7", "19200"));
        assert_eq!((back.ssh.user.as_str(), back.ssh.host.as_str()), ("me", "host"));
        assert_eq!(back.error, None);
        std::fs::write(&path, r#"{"kind": 12 ["#).unwrap();
        assert_eq!(Form::load(&path), Form::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
