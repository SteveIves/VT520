//! Application preferences: things that belong to this program rather than to the VT520's Set-Up
//! (which models the real terminal's features). The defaults for new profiles are stored as
//! `default-preferences.json`; each profile keeps its own copy in `profiles.json`.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ResizeMode {
    /// The terminal keeps its size; the font grows or shrinks to fill the window.
    ScaleFont,
    /// The font keeps its size; the terminal gains or loses rows and columns (like PuTTY).
    #[default]
    ChangeSize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub resize: ResizeMode,
    /// "white", "green" or "amber".
    pub colors: String,
    /// Show the colours hosts ask for with SGR (the 16 colours, the 256-colour palette and true colour).
    /// Off gives the monochrome VT520, which ignores them.
    pub ansi_colors: bool,
    /// The terminal type told to the host (`TERM` for a local shell, the SSH pty request, Telnet's
    /// TERMINAL-TYPE). A host sends colour only if its terminfo says this type has it, and `vt520` does not.
    pub terminal_type: String,
    /// Bold text in one of the standard colours 0-7 is drawn in its bright form, as most terminals do.
    pub bold_is_bright: bool,
    /// Cell height in pixels of the built-in font when the window does not scale it.
    pub font_height: usize,
    /// Whole-pixel magnification of a BDF font when the window does not scale it.
    pub bdf_scale: usize,
    /// Write everything sent and received to a log in the config folder, for diagnosing hosts.
    pub trace: bool,
    /// A TrueType/OpenType monospace font to draw with instead of the built-in one (for example a
    /// Nerd Font, which shell prompts such as Oh My Posh need). Empty means the built-in font.
    pub font_file: String,
    /// Decode host text as UTF-8 (falling back to 8-bit for bytes that are not valid UTF-8).
    pub utf8: bool,
    /// Close a tab automatically when the host closes its connection.
    pub close_on_disconnect: bool,
    /// Ask SSH passwords and host keys in the terminal (as PuTTY does) instead of in a dialog.
    pub ssh_prompts_in_terminal: bool,
    /// After logging in to SSH with a password typed at a prompt, ask whether to remember it. The
    /// "Don't ask me again" box in that question turns this off for the profile.
    pub offer_to_save_password: bool,
    /// Lines of output kept to scroll back through (0 keeps none).
    pub scrollback_lines: usize,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { resize: ResizeMode::default(), colors: "white".into(), ansi_colors: true, terminal_type: DEFAULT_TERMINAL_TYPE.into(), bold_is_bright: true, font_height: 16, bdf_scale: 1, trace: false, font_file: String::new(), utf8: true, close_on_disconnect: false, ssh_prompts_in_terminal: false, offer_to_save_password: true, scrollback_lines: DEFAULT_SCROLLBACK_LINES }
    }
}

impl Prefs {
    pub fn load(path: &Path) -> Result<Prefs, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str::<Prefs>(&text).map(Prefs::clamped).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Prefs::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self).unwrap_or_default())
    }

    /// The terminal type to announce: what was set, or `vt520` if it is empty or has anything but letters,
    /// digits and `-._+`.
    pub fn term_type(&self) -> &str {
        let t = self.terminal_type.trim();
        if t.is_empty() || !t.chars().all(|c| c.is_ascii_alphanumeric() || "-._+".contains(c)) {
            DEFAULT_TERMINAL_TYPE
        } else {
            t
        }
    }

    pub fn clamped(mut self) -> Prefs {
        self.font_height = self.font_height.clamp(MIN_FONT_HEIGHT, MAX_FONT_HEIGHT);
        self.bdf_scale = self.bdf_scale.clamp(1, 6);
        self.scrollback_lines = self.scrollback_lines.min(MAX_SCROLLBACK_LINES);
        self
    }
}

pub const DEFAULT_TERMINAL_TYPE: &str = "vt520";
/// Terminal types offered in Preferences. `vt525` is the colour VT520 and has 8 colours in terminfo;
/// `xterm-256color` promises 256 colours but also xterm features this emulator lacks.
pub const TERMINAL_TYPES: [&str; 3] = ["vt520", "vt525", "xterm-256color"];
/// Font heights offered in Preferences, in pixels at 100% display scaling.
pub const FONT_HEIGHTS: [usize; 14] = [8, 10, 12, 14, 16, 18, 20, 22, 24, 28, 32, 40, 48, 64];
/// Magnifications offered for a BDF font.
pub const BDF_SCALES: [usize; 6] = [1, 2, 3, 4, 5, 6];
pub const MIN_FONT_HEIGHT: usize = 8;
pub const MAX_FONT_HEIGHT: usize = 64;
pub const DEFAULT_SCROLLBACK_LINES: usize = 10_000;
pub const MAX_SCROLLBACK_LINES: usize = 100_000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_font_height_list_fits_the_limits_and_includes_the_default() {
        assert!(FONT_HEIGHTS.windows(2).all(|w| w[0] < w[1]), "sorted, no repeats");
        assert!(FONT_HEIGHTS.iter().all(|h| (MIN_FONT_HEIGHT..=MAX_FONT_HEIGHT).contains(h)));
        assert_eq!(Prefs::default().font_height, 16);
        assert!(FONT_HEIGHTS.contains(&Prefs::default().font_height));
    }

    #[test]
    fn the_terminal_type_falls_back_to_vt520_when_it_is_unusable() {
        let with = |t: &str| Prefs { terminal_type: t.into(), ..Prefs::default() };
        assert_eq!(with("vt525").term_type(), "vt525");
        assert_eq!(with(" xterm-256color ").term_type(), "xterm-256color");
        for bad in ["", "  ", "vt 520", "a;b", "x	y"] {
            assert_eq!(with(bad).term_type(), "vt520", "{bad:?}");
        }
    }

    #[test]
    fn missing_file_gives_defaults_and_partial_files_fill_in() {
        let dir = std::env::temp_dir().join(format!("vt520-prefs-test-{}", std::process::id()));
        let path = dir.join("prefs.json");
        assert_eq!(Prefs::load(&path).unwrap(), Prefs::default());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, r#"{"resize": "change_size", "font_height": 500}"#).unwrap();
        let p = Prefs::load(&path).unwrap();
        assert_eq!(p.resize, ResizeMode::ChangeSize);
        assert_eq!(p.font_height, MAX_FONT_HEIGHT, "out-of-range values are clamped");
        assert_eq!(p.colors, "white");
        assert!(p.ansi_colors && p.bold_is_bright, "a file from before colour support shows colour, bold as bright");
        assert_eq!(p.term_type(), "vt520");
        std::fs::write(&path, r#"{"ansi_colors": false}"#).unwrap();
        assert!(!Prefs::load(&path).unwrap().ansi_colors);
        std::fs::write(&path, r#"{"resize": "change_size", "font_height": 500}"#).unwrap();
        assert_eq!(p.scrollback_lines, 10_000, "scroll-back defaults to 10,000 lines");
        std::fs::write(&path, r#"{"scrollback_lines": 5000000}"#).unwrap();
        assert_eq!(Prefs::load(&path).unwrap().scrollback_lines, MAX_SCROLLBACK_LINES);
        std::fs::write(&path, r#"{"scrollback_lines": 0}"#).unwrap();
        assert_eq!(Prefs::load(&path).unwrap().scrollback_lines, 0, "0 turns it off");
        let q = Prefs { colors: "amber".into(), trace: true, ..Prefs::default() };
        q.save(&path).unwrap();
        assert_eq!(Prefs::load(&path).unwrap(), q);
        std::fs::write(&path, r#"{"resize": 3}"#).unwrap();
        assert!(Prefs::load(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
