//! The settings store: the current values of the Set-Up features, validated against the catalogue,
//! saved to and recalled from a JSON file, and converted to the core's [`TerminalConfig`].

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use vt520_core::TerminalConfig;

use crate::{Catalogue, DefaultValue, Kind};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Bool(bool),
    Text(String),
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Text(s.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingError {
    UnknownId(String),
    /// The feature is an action, dialog or group: it holds no value.
    NotAValue(String),
    WrongType { id: String, expected: &'static str },
    /// The text is not one of the feature's choices.
    BadChoice { id: String, value: String },
}

impl std::fmt::Display for SettingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SettingError::UnknownId(id) => write!(f, "unknown setting {id:?}"),
            SettingError::NotAValue(id) => write!(f, "{id:?} does not hold a value"),
            SettingError::WrongType { id, expected } => write!(f, "{id:?} expects a {expected} value"),
            SettingError::BadChoice { id, value } => write!(f, "{value:?} is not a choice for {id:?}"),
        }
    }
}

impl std::error::Error for SettingError {}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Settings {
    values: BTreeMap<String, Value>,
}

#[derive(Serialize, Deserialize)]
struct FileFormat {
    #[serde(default)]
    values: BTreeMap<String, serde_json::Value>,
}

impl Settings {
    /// The factory settings: every valued feature at its Table 2-10 default.
    pub fn factory(cat: &Catalogue) -> Self {
        let mut values = BTreeMap::new();
        for s in &cat.settings {
            match (s.kind, &s.default) {
                (Kind::Bool, Some(DefaultValue::Bool(b))) => {
                    values.insert(s.id.clone(), Value::Bool(*b));
                }
                (Kind::Enum | Kind::Text, Some(DefaultValue::Text(t))) => {
                    // Use the catalogue's spelling of the choice when there is one.
                    let t = s.choices.iter().find(|c| c.eq_ignore_ascii_case(t)).cloned().unwrap_or_else(|| t.clone());
                    values.insert(s.id.clone(), Value::Text(t));
                }
                _ => {}
            }
        }
        Settings { values }
    }

    pub fn get(&self, id: &str) -> Option<&Value> {
        self.values.get(id)
    }

    pub fn get_bool(&self, id: &str) -> Option<bool> {
        match self.values.get(id) {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    pub fn get_text(&self, id: &str) -> Option<&str> {
        match self.values.get(id) {
            Some(Value::Text(t)) => Some(t),
            _ => None,
        }
    }

    /// Set a value, checking it against the catalogue. Enum values are matched case-insensitively
    /// and stored with the catalogue's spelling.
    pub fn set(&mut self, cat: &Catalogue, id: &str, value: impl Into<Value>) -> Result<(), SettingError> {
        let s = cat.get(id).ok_or_else(|| SettingError::UnknownId(id.to_string()))?;
        let value = value.into();
        let stored = match (s.kind, value) {
            (Kind::Bool, v @ Value::Bool(_)) => v,
            (Kind::Bool, _) => return Err(SettingError::WrongType { id: id.into(), expected: "boolean" }),
            (Kind::Enum, Value::Text(t)) => {
                match s.choices.iter().find(|c| c.eq_ignore_ascii_case(&t)) {
                    Some(c) => Value::Text(c.clone()),
                    None if s.choices.is_empty() => Value::Text(t),
                    None => return Err(SettingError::BadChoice { id: id.into(), value: t }),
                }
            }
            (Kind::Enum, _) => return Err(SettingError::WrongType { id: id.into(), expected: "text" }),
            (Kind::Text, v @ Value::Text(_)) => v,
            (Kind::Text, _) => return Err(SettingError::WrongType { id: id.into(), expected: "text" }),
            _ => return Err(SettingError::NotAValue(id.into())),
        };
        self.values.insert(id.to_string(), stored);
        Ok(())
    }

    /// The JSON form of these settings. With `base`, only values that differ from it are written.
    pub fn to_value(&self, base: Option<&Settings>) -> serde_json::Value {
        let values = self
            .values
            .iter()
            .filter(|(k, v)| base.is_none_or(|b| b.values.get(*k) != Some(*v)))
            .map(|(k, v)| {
                let v = match v {
                    Value::Bool(b) => serde_json::Value::Bool(*b),
                    Value::Text(t) => serde_json::Value::String(t.clone()),
                };
                (k.clone(), v)
            })
            .collect();
        serde_json::to_value(FileFormat { values }).expect("settings serialise")
    }

    /// Serialise to JSON text. With `base`, only values that differ from it are written.
    pub fn to_json(&self, base: Option<&Settings>) -> String {
        serde_json::to_string_pretty(&self.to_value(base)).expect("settings serialise")
    }

    /// Apply JSON written by [`to_value`] over `base`. Entries that are unknown or invalid are
    /// skipped and returned as errors, so one bad entry never loses the rest.
    pub fn from_value(cat: &Catalogue, base: &Settings, value: serde_json::Value) -> Result<(Settings, Vec<SettingError>), serde_json::Error> {
        let file: FileFormat = serde_json::from_value(value)?;
        Ok(Settings::apply(cat, base, file))
    }

    /// Parse JSON text written by [`to_json`], applying the values over `base`.
    pub fn from_json(cat: &Catalogue, base: &Settings, text: &str) -> Result<(Settings, Vec<SettingError>), serde_json::Error> {
        let file: FileFormat = serde_json::from_str(text)?;
        Ok(Settings::apply(cat, base, file))
    }

    fn apply(cat: &Catalogue, base: &Settings, file: FileFormat) -> (Settings, Vec<SettingError>) {
        let mut out = base.clone();
        let mut errors = Vec::new();
        for (id, v) in file.values {
            let v = match v {
                serde_json::Value::Bool(b) => Value::Bool(b),
                serde_json::Value::String(t) => Value::Text(t),
                _ => {
                    errors.push(SettingError::WrongType { id, expected: "boolean or text" });
                    continue;
                }
            };
            if let Err(e) = out.set(cat, &id, v) {
                errors.push(e);
            }
        }
        (out, errors)
    }

    pub fn load_file(cat: &Catalogue, base: &Settings, path: &Path) -> std::io::Result<(Settings, Vec<SettingError>)> {
        let text = std::fs::read_to_string(path)?;
        Settings::from_json(cat, base, &text).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }

    /// Write every setting (not just the changed ones) so the file is easy to edit by hand.
    pub fn save_file(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, self.to_json(None))
    }

    /// The Terminal IDs the chosen emulation mode can announce. VT100 mode offers only the VT100 family and VT52 mode
    /// only VT52; announcing a VT520 there would promise features the mode does not have. (The manual lets Set-Up
    /// hold any combination, but it is a contradiction nobody wants.)
    pub fn terminal_ids_for_mode(emulation_mode: &str) -> &'static [&'static str] {
        match emulation_mode {
            "VT52" => &["VT52"],
            "VT100" => &["VT100", "VT101", "VT102"],
            _ => &["VT100", "VT101", "VT102", "VT220", "VT320", "VT420", "VT520"],
        }
    }

    /// The Terminal ID to host a mode starts with when it is chosen: the highest its device class announces. That is
    /// VT52 for VT52 mode, VT102 for VT100 mode (what it is compatible with) and VT520 otherwise.
    pub fn default_terminal_id_for_mode(emulation_mode: &str) -> &'static str {
        match emulation_mode {
            "VT52" => "VT52",
            "VT100" => "VT102",
            _ => "VT520",
        }
    }

    /// Choose an emulation mode, and with it that mode's Terminal ID to host.
    pub fn set_emulation_mode(&mut self, cat: &Catalogue, mode: &str) -> Result<(), SettingError> {
        self.set(cat, "emulation_mode", mode)?;
        let mode = self.get_text("emulation_mode").unwrap_or("VT520").to_string();
        self.set(cat, "terminal_id_to_host", Self::default_terminal_id_for_mode(&mode))
    }

    /// The Terminal ID to host that is in effect: the chosen one, unless the emulation mode cannot announce it (which
    /// only a hand-edited file can arrange), in which case the mode's own.
    pub fn effective_terminal_id(&self) -> &str {
        let chosen = self.get_text("terminal_id_to_host").unwrap_or("VT520");
        let mode = self.get_text("emulation_mode").unwrap_or("VT520");
        if Self::terminal_ids_for_mode(mode).contains(&chosen) {
            chosen
        } else {
            Self::default_terminal_id_for_mode(mode)
        }
    }

    /// The core's view of these settings.
    pub fn terminal_config(&self) -> TerminalConfig {
        let b = |id: &str| self.get_bool(id).unwrap_or(false);
        let t = |id: &str| self.get_text(id).unwrap_or("");
        let mut c = TerminalConfig::default();

        c.columns_132 = t("columns_per_page").starts_with("132");
        c.lines_per_page = t("lines_per_page")
            .split_whitespace()
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or(24);
        c.auto_wrap = b("auto_wrap");
        c.new_line = b("new_line_mode");
        c.screen_reverse = t("screen_background") == "light";
        c.cursor_visible = b("enable_cursor");
        c.cursor_style = match (t("cursor_display"), b("cursor_blink")) {
            ("underline", true) => 3,
            ("underline", false) => 4,
            (_, true) => 1,
            (_, false) => 2,
        };
        c.smooth_scroll = t("scrolling_mode") != "jump";
        c.no_clear_on_column_change = !b("clear_on_change");
        c.tx_8bit_c1 = !b("transmit_7bit_controls");
        c.nrcs_7bit = b("nrcs_7bit");
        (c.level, c.vt52) = match t("emulation_mode") {
            "VT100" => (1, false),
            "VT52" => (1, true),
            _ => (5, false),
        };
        c.terminal_id = match self.effective_terminal_id() {
            // VT52 mode answers as a VT52 whatever this is; it is what a host gets after leaving VT52 mode.
            "VT52" => 2,
            "VT100" => 0,
            "VT101" => 1,
            "VT102" => 2,
            "VT220" => 5,
            "VT320" => 7,
            "VT420" => 9,
            _ => 10,
        };
        c.default_latin1 = t("vt_default_char_set") != "DEC Multinational";
        c.answerback = t("answerback_message").chars().map(|ch| if (ch as u32) < 256 { ch as u32 as u8 } else { b'?' }).collect();
        c.local_echo = b("local_echo");
        c.app_cursor = b("application_cursor_keys");
        c.app_keypad = b("application_keypad_mode");
        c.autorepeat = t("auto_repeat") != "Off";
        c.print_full_page = t("print_extent") != "scrolling region";
        c.print_form_feed = t("print_terminator") == "FF";
        c.autoprint = t("print_mode") == "autoprint";
        c.status_type = match t("status_display") {
            "none" => 0,
            "host writable" => 2,
            _ => 1,
        };
        c.private_modes = vec![
            (34, t("cursor_direction") == "right to left"),
            (61, b("vertical_coupling")),
            (64, b("page_coupling")),
            (68, b("data_processing_keys")),
            (96, t("copy_direction") == "right to left"),
            (97, t("crt_saver") != "Never"),
            (98, b("auto_resize")),
            (101, b("answerback_concealed")),
            (102, b("ignore_null")),
            (103, b("half_duplex")),
            (106, b("overscan")),
        ];
        c
    }
}

/// The three copies of the settings the terminal keeps (manual 2.3): the factory defaults, the ones
/// saved in non-volatile memory, and the ones in use.
#[derive(Debug, Clone)]
pub struct SetupStore {
    pub factory: Settings,
    pub saved: Settings,
    pub current: Settings,
}

impl SetupStore {
    pub fn new(cat: &Catalogue) -> Self {
        let f = Settings::factory(cat);
        SetupStore { saved: f.clone(), current: f.clone(), factory: f }
    }

    /// "Save settings": copy the current values to non-volatile memory.
    pub fn save(&mut self) {
        self.saved = self.current.clone();
    }

    /// "Recall saved settings".
    pub fn recall(&mut self) {
        self.current = self.saved.clone();
    }

    /// "Restore factory defaults".
    pub fn restore_factory(&mut self) {
        self.current = self.factory.clone();
        self.saved = self.factory.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat() -> Catalogue {
        Catalogue::load()
    }

    #[test]
    fn factory_values_match_the_catalogue() {
        let c = cat();
        let s = Settings::factory(&c);
        assert_eq!(s.get_bool("auto_wrap"), Some(false));
        assert_eq!(s.get_bool("clear_on_change"), Some(true));
        assert_eq!(s.get_text("scrolling_mode"), Some("jump"));
        assert_eq!(s.get_text("transmit_speed"), Some("9600 baud"));
    }

    #[test]
    fn set_validates_type_and_choice() {
        let c = cat();
        let mut s = Settings::factory(&c);
        assert!(s.set(&c, "auto_wrap", true).is_ok());
        assert_eq!(s.get_bool("auto_wrap"), Some(true));
        assert!(matches!(s.set(&c, "auto_wrap", "yes"), Err(SettingError::WrongType { .. })));
        assert!(matches!(s.set(&c, "nope", true), Err(SettingError::UnknownId(_))));
        assert!(matches!(s.set(&c, "scrolling_mode", "warp"), Err(SettingError::BadChoice { .. })));
        assert!(matches!(s.set(&c, "clear_display", true), Err(SettingError::NotAValue(_))));
        // Case-insensitive match, stored with the catalogue's spelling.
        s.set(&c, "scrolling_mode", "FAST SMOOTH").unwrap();
        assert_eq!(s.get_text("scrolling_mode"), Some("fast smooth"));
    }

    #[test]
    fn every_factory_enum_value_is_a_choice() {
        let c = cat();
        let f = Settings::factory(&c);
        for st in c.in_scope().filter(|s| s.kind == Kind::Enum && !s.choices.is_empty()) {
            if let Some(v) = f.get_text(&st.id) {
                assert!(st.choices.iter().any(|ch| ch == v), "{}: {v:?}", st.id);
            }
        }
    }

    #[test]
    fn json_round_trip_writes_only_differences() {
        let c = cat();
        let f = Settings::factory(&c);
        let mut s = f.clone();
        s.set(&c, "auto_wrap", true).unwrap();
        s.set(&c, "answerback_message", "hello").unwrap();
        let text = s.to_json(Some(&f));
        assert!(text.contains("\"auto_wrap\": true") && text.contains("answerback_message"));
        assert!(!text.contains("transmit_speed"));
        let (back, errs) = Settings::from_json(&c, &f, &text).unwrap();
        assert!(errs.is_empty());
        assert_eq!(back, s);
    }

    #[test]
    fn save_file_writes_every_setting() {
        let c = cat();
        let f = Settings::factory(&c);
        let dir = std::env::temp_dir().join(format!("vt520-settings-all-{}", std::process::id()));
        let path = dir.join("settings.json");
        f.save_file(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("transmit_speed") && text.contains("auto_wrap"), "factory values are written too");
        let (back, errs) = Settings::load_file(&c, &f, &path).unwrap();
        assert!(errs.is_empty());
        assert_eq!(back, f);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_entries_are_skipped_not_fatal() {
        let c = cat();
        let f = Settings::factory(&c);
        let (s, errs) = Settings::from_json(&c, &f, r#"{"values": {"auto_wrap": true, "bogus": 1, "scrolling_mode": "warp"}}"#).unwrap();
        assert_eq!(errs.len(), 2);
        assert_eq!(s.get_bool("auto_wrap"), Some(true));
        assert_eq!(s.get_text("scrolling_mode"), Some("jump"));
    }

    #[test]
    fn factory_settings_give_the_default_terminal_config() {
        let c = cat();
        let cfg = Settings::factory(&c).terminal_config();
        let d = TerminalConfig::default();
        // The one deliberate difference: the catalogue's lines-per-page default is spelled out.
        assert_eq!(cfg.lines_per_page, d.lines_per_page);
        assert_eq!(cfg.columns_132, d.columns_132);
        assert_eq!(cfg.auto_wrap, d.auto_wrap);
        assert_eq!(cfg.cursor_style, d.cursor_style);
        assert_eq!(cfg.default_latin1, d.default_latin1);
        assert_eq!(cfg.terminal_id, d.terminal_id);
        assert_eq!(cfg.level, d.level);
        assert_eq!(cfg.tx_8bit_c1, d.tx_8bit_c1);
        assert_eq!(cfg.print_full_page, d.print_full_page);
        assert_eq!(cfg.status_type, d.status_type);
        assert_eq!(cfg.autorepeat, d.autorepeat);
    }

    #[test]
    fn vt100_mode_announces_only_a_vt100_family_id() {
        let c = cat();
        let mut s = Settings::factory(&c);
        assert_eq!(s.effective_terminal_id(), "VT520");
        s.set(&c, "terminal_id_to_host", "VT420").unwrap();
        s.set_emulation_mode(&c, "VT100").unwrap();
        assert_eq!(s.get_text("terminal_id_to_host"), Some("VT102"), "choosing VT100 mode chooses VT102");
        assert_eq!(s.terminal_config().terminal_id, 2);
        s.set(&c, "terminal_id_to_host", "VT101").unwrap();
        assert_eq!(s.effective_terminal_id(), "VT101", "another VT100-family ID can still be chosen");
        s.set_emulation_mode(&c, "VT52").unwrap();
        assert_eq!(s.get_text("terminal_id_to_host"), Some("VT52"), "VT52 mode reports VT52");
        assert_eq!(Settings::terminal_ids_for_mode("VT52"), ["VT52"]);
        s.set_emulation_mode(&c, "VT520").unwrap();
        assert_eq!(s.get_text("terminal_id_to_host"), Some("VT520"), "and VT520 mode goes back to VT520");
        // A hand-edited file that pairs VT100 mode with a VT420 ID still announces a VT102.
        s.set(&c, "emulation_mode", "VT100").unwrap();
        s.set(&c, "terminal_id_to_host", "VT420").unwrap();
        assert_eq!(s.effective_terminal_id(), "VT102");
        s.set(&c, "emulation_mode", "VT52").unwrap();
        assert_eq!(s.effective_terminal_id(), "VT52");
        assert_eq!(Settings::terminal_ids_for_mode("VT100"), ["VT100", "VT101", "VT102"]);
        assert!(!Settings::terminal_ids_for_mode("VT520").contains(&"VT52"), "VT52 is a mode of its own");
    }

    #[test]
    fn settings_change_the_terminal() {
        let c = cat();
        let mut s = Settings::factory(&c);
        s.set(&c, "columns_per_page", "132 columns").unwrap();
        s.set(&c, "lines_per_page", "36 lines x 2 pages").unwrap();
        s.set(&c, "auto_wrap", true).unwrap();
        s.set(&c, "answerback_message", "vt520").unwrap();
        s.set(&c, "terminal_id_to_host", "VT220").unwrap();
        s.set(&c, "vt_default_char_set", "DEC Multinational").unwrap();
        s.set(&c, "transmit_7bit_controls", false).unwrap();
        let mut t = vt520_core::Terminal::with_config(s.terminal_config());
        assert_eq!((t.cols(), t.rows()), (132, 36));
        t.feed(b"\x05\x1b[c\x1b[?7$p");
        let latin1 = |b: Vec<u8>| b.iter().map(|&c| char::from(c)).collect::<String>();
        let out = latin1(t.take_output());
        assert!(out.starts_with("vt520\u{9b}?62;1;2;7;8c"), "{out:?}");
        assert!(out.ends_with("\u{9b}?7;1$y"), "{out:?}");
        // RIS recalls the same configuration.
        t.feed(b"\x1b[?7l\x1bc");
        t.feed(b"\x1b[?7$p");
        assert!(latin1(t.take_output()).ends_with("?7;1$y"));
    }

    #[test]
    fn store_save_recall_and_factory() {
        let c = cat();
        let mut st = SetupStore::new(&c);
        st.current.set(&c, "auto_wrap", true).unwrap();
        st.recall();
        assert_eq!(st.current.get_bool("auto_wrap"), Some(false));
        st.current.set(&c, "auto_wrap", true).unwrap();
        st.save();
        st.current.set(&c, "auto_wrap", false).unwrap();
        st.recall();
        assert_eq!(st.current.get_bool("auto_wrap"), Some(true));
        st.restore_factory();
        assert_eq!(st.current.get_bool("auto_wrap"), Some(false));
        assert_eq!(st.saved.get_bool("auto_wrap"), Some(false));
    }
}
