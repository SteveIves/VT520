//! Set-Up feature catalogue for the VT520.
//!
//! The catalogue is data (`data/setup.toml`), transcribed from the programmer manual's
//! Table 2-10, so the Set-Up UI, the settings store and the host-control-function
//! handlers can all be driven from one source of truth.

pub mod settings;

use serde::Deserialize;

const CATALOGUE_TOML: &str = include_str!("../data/setup.toml");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Bool,
    Enum,
    Text,
    Action,
    Dialog,
    Group,
}

/// Which part of the project a feature belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// In scope: VT520 operation.
    Vt,
    /// WYSE/TVI/ADDS ASCII emulation. Deferred.
    Ascii,
    /// VT525 colour. Out of scope.
    Color525,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Setting {
    pub id: String,
    pub menu: String,
    pub label: String,
    pub kind: Kind,
    pub scope: Scope,
    /// `true`/`false` for booleans, the manual's wording otherwise.
    #[serde(default)]
    pub default: Option<DefaultValue>,
    /// Host control functions that read or change this feature (e.g. `DECSCNM`).
    #[serde(default)]
    pub host: Vec<String>,
    /// Allowed values for `Kind::Enum`. Empty until filled in from the manual's figures.
    #[serde(default)]
    pub choices: Vec<String>,
    /// Id of the setting this one is nested under in the Set-Up display.
    #[serde(default)]
    pub parent: Option<String>,
    /// Open questions, manual inconsistencies and sources for this entry.
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum DefaultValue {
    Bool(bool),
    Text(String),
}

#[derive(Debug, Deserialize)]
pub struct Catalogue {
    #[serde(rename = "setting")]
    pub settings: Vec<Setting>,
}

impl Catalogue {
    /// Parse the embedded catalogue. Panics if the embedded data is malformed,
    /// which the unit tests rule out.
    pub fn load() -> Self {
        toml::from_str(CATALOGUE_TOML).expect("embedded setup.toml is valid")
    }

    pub fn get(&self, id: &str) -> Option<&Setting> {
        self.settings.iter().find(|s| s.id == id)
    }

    pub fn in_scope(&self) -> impl Iterator<Item = &Setting> {
        self.settings.iter().filter(|s| s.scope == Scope::Vt)
    }

    /// Settings that a host control function can change, keyed by mnemonic.
    pub fn by_host_code<'a>(&'a self, code: &'a str) -> impl Iterator<Item = &'a Setting> {
        self.settings
            .iter()
            .filter(move |s| s.host.iter().any(|h| h == code))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalogue_parses() {
        let c = Catalogue::load();
        assert!(c.settings.len() > 100);
    }

    #[test]
    fn ids_are_unique() {
        let c = Catalogue::load();
        let mut seen = HashSet::new();
        for s in &c.settings {
            assert!(seen.insert(&s.id), "duplicate id {}", s.id);
        }
    }

    #[test]
    fn parents_exist() {
        let c = Catalogue::load();
        for s in &c.settings {
            if let Some(p) = &s.parent {
                assert!(c.get(p).is_some(), "{} has unknown parent {}", s.id, p);
            }
        }
    }

    #[test]
    fn bool_defaults_are_bool() {
        let c = Catalogue::load();
        for s in &c.settings {
            if let (Kind::Bool, Some(d)) = (s.kind, &s.default) {
                assert!(matches!(d, DefaultValue::Bool(_)), "{}", s.id);
            }
        }
    }

    #[test]
    fn known_defaults() {
        let c = Catalogue::load();
        assert_eq!(c.get("screen_background").unwrap().default, Some(DefaultValue::Text("dark".into())));
        assert_eq!(c.get("transmit_speed").unwrap().default, Some(DefaultValue::Text("9600 baud".into())));
        assert_eq!(c.get("clear_on_change").unwrap().default, Some(DefaultValue::Bool(true)));
        assert_eq!(c.get("auto_wrap").unwrap().default, Some(DefaultValue::Bool(false)));
    }

    #[test]
    fn host_code_lookup() {
        let c = Catalogue::load();
        let ids: Vec<_> = c.by_host_code("DECSCNM").map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["screen_background"]);
    }

    #[test]
    fn text_defaults_are_valid_choices() {
        let c = Catalogue::load();
        for s in &c.settings {
            if let (Kind::Enum, Some(DefaultValue::Text(d))) = (s.kind, &s.default) {
                if s.choices.is_empty() || s.note.as_deref().is_some_and(|n| n.contains("Default S1")) {
                    continue;
                }
                assert!(
                    s.choices.iter().any(|ch| ch.eq_ignore_ascii_case(d)),
                    "{}: default {:?} not in {:?}", s.id, d, s.choices
                );
            }
        }
    }

    /// Not a failure: lists enum features whose `choices` are still to be transcribed.
    #[test]
    fn report_missing_choices() {
        let c = Catalogue::load();
        let missing: Vec<_> = c
            .in_scope()
            .filter(|s| s.kind == Kind::Enum && s.choices.is_empty())
            .map(|s| s.id.as_str())
            .collect();
        eprintln!("{} in-scope enum features still lack choices: {:?}", missing.len(), missing);
    }
}
