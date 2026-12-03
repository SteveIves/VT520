//! Maps PC key events to VT520 key sequences (manual chapter 8).
//!
//! The mapper is independent of any GUI toolkit. The application turns its own key events into
//! [`KeyEvent`]s; [`Keyboard::translate`] answers with what to send to the host, what to echo to the
//! screen, or which local function (Set-Up, Hold, Print, ...) to run.
//!
//! What it does not model: compose sequences (DEC compose), Caps Lock function (Shift Lock / Reverse
//! Lock: the characters come from the operating system's layout, which already applies Caps Lock),
//! DECKPM key position reports and DECSMKR modifier reporting. See docs/KEYBOARD.md.

use vt520_core::charset::Charset;
use vt520_core::{KeyAction, KeyboardModes, Terminal};

/// Keypad keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pad {
    Digit(u8),
    Decimal,
    Enter,
    Plus,
    Minus,
    Multiply,
    Divide,
}

/// A key. Text keys carry the character the key produces on its own (before Ctrl) so that control
/// codes can be derived; the text actually typed, with Shift, AltGr and dead keys applied by the
/// operating system, goes in [`KeyEvent::text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    Backspace,
    Escape,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    /// F1..=F20 (the PC keyboard has F1-F12; F13-F20 come from the extend modifier).
    F(u8),
    PrintScreen,
    ScrollLock,
    Pause,
    /// PF1..=PF4. The app gives these to the top row of the numeric keypad (Num Lock, /, *, -).
    Pf(u8),
    Keypad(Pad),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// The "extend" modifier: Caps Lock held while another key is pressed (manual 8.6.4).
    pub extend: bool,
}

impl Mods {
    /// The modifier number used by DECPFK and in modified key sequences:
    /// 1 normal, 2 Shift, 3 Alt, 4 Alt+Shift, 5 Ctrl, 6 Shift+Ctrl, 7 Alt+Ctrl, 8 all.
    pub fn number(self) -> u8 {
        1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.ctrl)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub mods: Mods,
    /// Text produced by the key with the layout's modifiers applied, if any.
    pub text: Option<String>,
}

impl KeyEvent {
    pub fn new(key: Key, mods: Mods) -> Self {
        KeyEvent { key, mods, text: None }
    }

    /// A plain typed character.
    pub fn typed(c: char) -> Self {
        KeyEvent { key: Key::Char(c), mods: Mods::default(), text: Some(c.to_string()) }
    }
}

/// Local terminal functions (manual Table 8-6), by function number where one exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalFunction {
    Hold,
    Print,
    SetUp,
    SessionForward,
    Break,
    HardReset,
    ToggleAutoprint,
    Disconnect,
    SendAnswerback,
    PrintComposedMainDisplay,
    SessionBackward,
    PanUp,
    PanDown,
    PanPrevPage,
    PanNextPage,
    CopyPasteMode,
    ToggleKeyclick,
    ToggleCapsLock,
    ToggleNumLock,
    ToggleStyle,
}

impl LocalFunction {
    /// The function number of Table 8-6 (as used by DECPFK).
    pub fn number(self) -> u16 {
        match self {
            LocalFunction::Hold => 1,
            LocalFunction::Print => 2,
            LocalFunction::SetUp => 3,
            LocalFunction::SessionForward => 4,
            LocalFunction::Break => 5,
            LocalFunction::HardReset => 7,
            LocalFunction::ToggleAutoprint => 8,
            LocalFunction::Disconnect => 9,
            LocalFunction::SendAnswerback => 10,
            LocalFunction::PrintComposedMainDisplay => 11,
            LocalFunction::SessionBackward => 12,
            LocalFunction::PanUp => 20,
            LocalFunction::PanDown => 21,
            LocalFunction::PanPrevPage => 24,
            LocalFunction::PanNextPage => 25,
            LocalFunction::CopyPasteMode => 30,
            LocalFunction::ToggleCapsLock => 51,
            LocalFunction::ToggleNumLock => 52,
            LocalFunction::ToggleStyle => 53,
            LocalFunction::ToggleKeyclick => 151,
        }
    }

    pub fn from_number(n: u16) -> Option<Self> {
        use LocalFunction::*;
        Some(match n {
            1 => Hold,
            2 => Print,
            3 => SetUp,
            4 => SessionForward,
            5 => Break,
            7 => HardReset,
            8 => ToggleAutoprint,
            9 => Disconnect,
            10 => SendAnswerback,
            11 => PrintComposedMainDisplay,
            12 => SessionBackward,
            20 => PanUp,
            21 => PanDown,
            24 => PanPrevPage,
            25 => PanNextPage,
            30 => CopyPasteMode,
            51 => ToggleCapsLock,
            52 => ToggleNumLock,
            53 => ToggleStyle,
            151 => ToggleKeyclick,
            _ => return None,
        })
    }
}

/// What a key press does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    /// Nothing (ignored key, locked keyboard, inoperative key).
    None,
    /// Send these bytes to the host.
    Send(Vec<u8>),
    /// Display these bytes on the screen only (a "local" programmed key).
    Echo(Vec<u8>),
    /// Run a local terminal function.
    Local(LocalFunction),
}

/// The two keyboard styles of the Enhanced PC layout (manual 8.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// DEC VT style: keys send the same sequences as the VT layout.
    Vt,
    /// IBM PC style (the default).
    IbmPc,
}

/// The character set the keyboard produces (Set-Up "VT default character set"/keyboard language).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardCharset {
    /// ISO Latin-1.
    Latin1,
    /// DEC Multinational (DEC Supplemental).
    DecMultinational,
}

#[derive(Debug, Clone)]
pub struct Keyboard {
    pub style: Style,
    pub charset: KeyboardCharset,
    /// Num Lock state (IBM PC style numeric keypad). The app keeps the real Num Lock on, so the
    /// keypad is always in numeric mode and the key itself is PF1.
    pub num_lock: bool,
    /// Caps Lock state, for the indicator only (the OS applies it to the text).
    pub caps_lock: bool,
    /// The Escape key sends what the VT DO key (F16) sends, as the PC keyboard has no DO key. Escape
    /// is still reachable as Ctrl+[. Turn this off to make Escape send ESC.
    pub escape_is_do: bool,
}

impl Default for Keyboard {
    fn default() -> Self {
        Keyboard {
            style: Style::IbmPc,
            charset: KeyboardCharset::Latin1,
            num_lock: true,
            caps_lock: false,
            escape_is_do: true,
        }
    }
}

const TILDE_NUMBERS: [u8; 20] = [11, 12, 13, 14, 15, 17, 18, 19, 20, 21, 23, 24, 25, 26, 28, 29, 31, 32, 33, 34];

impl Keyboard {
    pub fn new(style: Style) -> Self {
        Keyboard { style, ..Keyboard::default() }
    }

    /// Encode a typed character in the keyboard character set. Characters outside it are ignored
    /// ("All other graphic character keystrokes are ignored", manual 8.6.1).
    pub fn encode_char(&self, c: char) -> Option<u8> {
        let u = c as u32;
        if (0x20..0x7F).contains(&u) {
            return Some(u as u8);
        }
        match self.charset {
            KeyboardCharset::Latin1 => (0xA0..=0xFF).contains(&u).then_some(u as u8),
            KeyboardCharset::DecMultinational => {
                (0xA0..=0xFF).find(|&b| Charset::DecSupplemental.map(b as u8) == c && c != ' ').map(|b| b as u8)
            }
        }
    }

    fn csi(m: &KeyboardModes, body: &str) -> Vec<u8> {
        let mut v = if m.c1_8bit { vec![0x9B] } else { vec![0x1B, b'['] };
        v.extend_from_slice(body.as_bytes());
        v
    }

    fn ss3(m: &KeyboardModes, fin: u8) -> Vec<u8> {
        let mut v = if m.c1_8bit { vec![0x8F] } else { vec![0x1B, b'O'] };
        v.push(fin);
        v
    }

    /// The key station number (manual Figure 8-6) of keys outside the main alphanumeric array.
    pub fn station(key: Key) -> Option<u16> {
        Some(match key {
            Key::Escape => 110,
            Key::F(n @ 1..=12) => 111 + u16::from(n),
            Key::PrintScreen => 124,
            Key::ScrollLock => 125,
            Key::Pause => 126,
            Key::Insert => 75,
            Key::Delete => 76,
            Key::Home => 80,
            Key::End => 81,
            Key::PageUp => 85,
            Key::PageDown => 86,
            Key::Up => 83,
            Key::Left => 79,
            Key::Down => 84,
            Key::Right => 89,
            Key::Backspace => 15,
            Key::Tab => 16,
            Key::Enter => 43,
            Key::Pf(1) => 90,
            Key::Pf(2) => 95,
            Key::Pf(3) => 100,
            Key::Pf(4) => 105,
            Key::Keypad(p) => match p {
                Pad::Divide => 95,
                Pad::Multiply => 100,
                Pad::Minus => 105,
                Pad::Digit(7) => 91,
                Pad::Digit(8) => 96,
                Pad::Digit(9) => 101,
                Pad::Plus => 106,
                Pad::Digit(4) => 92,
                Pad::Digit(5) => 97,
                Pad::Digit(6) => 102,
                Pad::Digit(1) => 93,
                Pad::Digit(2) => 98,
                Pad::Digit(3) => 103,
                Pad::Enter => 108,
                Pad::Digit(0) => 94,
                Pad::Decimal => 104,
                Pad::Digit(_) => return None,
            },
            _ => return None,
        })
    }

    /// Translate a key press. `term` supplies the modes and the programmed keys.
    pub fn translate(&mut self, ev: &KeyEvent, term: &Terminal) -> Output {
        let m = term.keyboard_modes();

        // Escape stands in for the DO key (F16). A reprogrammed Escape key (DECPFK) is looked up by
        // its own station; a reprogrammed DO (DECUDK F16) is what the stand-in sends.
        let physical = ev.key;
        let as_do;
        let ev = if self.escape_is_do && ev.key == Key::Escape {
            as_do = KeyEvent { key: Key::F(16), mods: ev.mods, text: None };
            &as_do
        } else {
            ev
        };

        // Keys the host has reprogrammed (DECPFK, DECUDK) take priority over everything else.
        if let Some(out) = self.programmed(ev, physical, term) {
            return if m.locked && !matches!(out, Output::Local(_)) { Output::None } else { out };
        }

        if let Some(f) = self.local_function(ev) {
            return Output::Local(f);
        }

        if m.locked {
            return Output::None;
        }
        match self.sequence(ev, &m) {
            Some(bytes) => Output::Send(bytes),
            None => Output::None,
        }
    }

    /// DECUDK and DECPFK definitions for this key press.
    /// `physical` is the key actually pressed, which names the DECPFK station (`ev` may be a stand-in,
    /// as for Escape standing in for DO). A definition of the pressed key itself beats one of the key
    /// it stands in for.
    fn programmed(&self, ev: &KeyEvent, physical: Key, term: &Terminal) -> Option<Output> {
        let standing_in = physical != ev.key;
        if standing_in {
            if let Some(out) = Self::decpfk(physical, ev.mods, term) {
                return Some(out);
            }
        }
        let mods = ev.mods;
        if let Key::F(n) = ev.key {
            if let Some(kyn) = TILDE_NUMBERS.get(usize::from(n).wrapping_sub(1)) {
                let plane = match (mods.shift, mods.alt) {
                    (false, false) => 1,
                    (true, false) => 2,
                    (false, true) => 3,
                    (true, true) => 4,
                };
                if let Some(bytes) = term.udk(*kyn, plane) {
                    return Some(Output::Send(bytes.to_vec()));
                }
            }
        }
        if standing_in {
            return None;
        }
        Self::decpfk(physical, mods, term)
    }

    /// The DECPFK definition of a key with these modifiers.
    fn decpfk(key: Key, mods: Mods, term: &Terminal) -> Option<Output> {
        let station = Self::station(key)?;
        match term.programmed_key(station, mods.number())? {
            KeyAction::Inoperative => Some(Output::None),
            KeyAction::Local(n) => Some(LocalFunction::from_number(*n).map_or(Output::None, Output::Local)),
            KeyAction::Uds { bytes, direction } => Some(if *direction == 1 {
                Output::Echo(bytes.clone())
            } else {
                Output::Send(bytes.clone())
            }),
        }
    }

    /// The default local functions (manual Table 8-6).
    fn local_function(&self, ev: &KeyEvent) -> Option<LocalFunction> {
        use LocalFunction::*;
        let m = ev.mods;
        match (self.style, ev.key) {
            (Style::Vt, Key::F(n @ 1..=5)) if !m.extend => Some(match (n, m.shift, m.ctrl) {
                (1, _, _) => Hold,
                (2, false, false) => Print,
                (2, true, false) => PrintComposedMainDisplay,
                (2, _, true) => ToggleAutoprint,
                (3, _, true) => HardReset,
                (3, ..) => SetUp,
                (4, false, _) => SessionForward,
                (4, true, _) => SessionBackward,
                (5, true, _) => Disconnect,
                (5, _, true) => SendAnswerback,
                (5, ..) => Break,
                _ => return None,
            }),
            (Style::IbmPc, Key::ScrollLock) => Some(Hold),
            (Style::IbmPc, Key::PrintScreen) => Some(match (m.ctrl, m.shift, m.extend || m.alt) {
                (true, _, true) => HardReset,
                (true, _, false) => ToggleAutoprint,
                (_, true, false) => PrintComposedMainDisplay,
                (_, _, true) => SetUp,
                _ => Print,
            }),
            (Style::IbmPc, Key::Pause) => Some(match (m.ctrl, m.shift, m.extend) {
                (true, _, true) => SendAnswerback,
                (_, true, true) => Disconnect,
                (_, _, true) => Break,
                _ => return None,
            }),
            (_, Key::Keypad(Pad::Digit(0))) if m.extend => {
                Some(if m.shift { SessionBackward } else { SessionForward })
            }
            (_, Key::Keypad(Pad::Multiply)) if m.ctrl && !m.shift => Some(PanUp),
            (_, Key::Keypad(Pad::Plus)) if m.ctrl && !m.shift => Some(PanDown),
            (_, Key::PageUp) if m.ctrl => Some(PanPrevPage),
            (_, Key::PageDown) if m.ctrl => Some(PanNextPage),
            _ => None,
        }
    }

    /// The sequence a key sends by default.
    fn sequence(&self, ev: &KeyEvent, m: &KeyboardModes) -> Option<Vec<u8>> {
        let mods = ev.mods;
        match ev.key {
            Key::Char(c) => self.char_key(ev, c),
            Key::Enter => Some(if m.newline { vec![0x0D, 0x0A] } else { vec![0x0D] }),
            Key::Tab => Some(if mods.shift && !mods.ctrl && !m.vt52 {
                Self::csi(m, "Z")
            } else {
                vec![0x09]
            }),
            Key::Backspace => Some(vec![if m.backarrow_sends_bs { 0x08 } else { 0x7F }]),
            Key::Escape => Some(vec![0x1B]),
            // The six editing keys are the VT ones in both styles: Find, Insert Here, Remove, Select,
            // Prev Screen, Next Screen. (Table 8-3 has the IBM PC style send DEL and CSI H for Delete
            // and Home; the project deliberately does not.) Ctrl+Delete is still CAN.
            Key::Delete if mods.ctrl => Some(vec![0x18]),
            Key::Delete => Some(Self::editing(m, 3, mods)),
            Key::Insert => Some(Self::editing(m, 2, mods)),
            Key::End => Some(Self::editing(m, 4, mods)),
            Key::PageUp => Some(Self::editing(m, 5, mods)),
            Key::PageDown => Some(Self::editing(m, 6, mods)),
            Key::Home => Some(Self::editing(m, 1, mods)),
            Key::Up => Some(Self::cursor_key(m, b'A', mods, true)),
            Key::Down => Some(Self::cursor_key(m, b'B', mods, true)),
            Key::Right => Some(Self::cursor_key(m, b'C', mods, true)),
            Key::Left => Some(Self::cursor_key(m, b'D', mods, true)),
            Key::F(n) => self.function_key(m, n, mods),
            Key::PrintScreen | Key::ScrollLock | Key::Pause => {
                // Top-row keys F13-F15 in VT style; local functions in IBM PC style (handled earlier).
                let n = match ev.key {
                    Key::PrintScreen => 13,
                    Key::ScrollLock => 14,
                    _ => 15,
                };
                self.function_key(m, n, mods)
            }
            Key::Pf(n @ 1..=4) => {
                // PF1-PF4 send the same in every mode (VT52 mode drops the SS3 for a bare ESC).
                let fin = b'P' + n - 1;
                Some(if m.vt52 { vec![0x1B, fin] } else { Self::ss3(m, fin) })
            }
            Key::Pf(_) => None,
            Key::Keypad(p) => self.keypad(m, p, ev),
        }
    }

    fn char_key(&self, ev: &KeyEvent, c: char) -> Option<Vec<u8>> {
        let mods = ev.mods;
        if mods.ctrl {
            // Manual Table 8-12.
            let code = match c {
                ' ' | '@' | '2' => 0x00,
                'a'..='z' => c as u8 - b'a' + 1,
                'A'..='Z' => c as u8 - b'A' + 1,
                '[' | '3' => 0x1B,
                '\\' | '4' => 0x1C,
                ']' | '5' => 0x1D,
                '^' | '~' | '6' => 0x1E,
                '/' | '?' | '7' => 0x1F,
                '8' => 0x7F,
                _ => return None,
            };
            return Some(vec![code]);
        }
        let text = ev.text.clone().unwrap_or_else(|| c.to_string());
        let bytes: Vec<u8> = text.chars().filter_map(|ch| self.encode_char(ch)).collect();
        (!bytes.is_empty()).then_some(bytes)
    }

    /// `CSI n ~`, with the modifier number when a modifier is held.
    fn editing(m: &KeyboardModes, n: u8, mods: Mods) -> Vec<u8> {
        if mods.number() > 1 {
            Self::csi(m, &format!("{n};{}~", mods.number()))
        } else {
            Self::csi(m, &format!("{n}~"))
        }
    }

    fn cursor_key(m: &KeyboardModes, fin: u8, mods: Mods, honour_ckm: bool) -> Vec<u8> {
        if m.vt52 {
            return vec![0x1B, fin];
        }
        if mods.number() > 1 {
            return Self::csi(m, &format!("1;{}{}", mods.number(), char::from(fin)));
        }
        if honour_ckm && m.app_cursor {
            Self::ss3(m, fin)
        } else {
            Self::csi(m, &char::from(fin).to_string())
        }
    }

    fn function_key(&self, m: &KeyboardModes, n: u8, mods: Mods) -> Option<Vec<u8>> {
        if m.vt52 || n == 0 {
            return None;
        }
        // Caps Lock/F1..F10 generate F11..F20.
        let n = if mods.extend && n <= 10 { n + 10 } else { n };
        let num = *TILDE_NUMBERS.get(usize::from(n) - 1)?;
        Some(Self::editing(m, num, mods))
    }

    fn keypad(&self, m: &KeyboardModes, p: Pad, ev: &KeyEvent) -> Option<Vec<u8>> {
        // PF1-PF4 (Num Lock, /, *, -) in VT style always send application sequences.
        let pf = |fin| Some(if m.vt52 { vec![0x1B, fin] } else { Self::ss3(m, fin) });
        let app = |fin: u8| {
            Some(if m.vt52 { vec![0x1B, b'?', fin] } else { Self::ss3(m, fin) })
        };
        let mods = ev.mods;
        if self.style == Style::Vt {
            match p {
                Pad::Divide => return pf(b'Q'),
                Pad::Multiply => return pf(b'R'),
                Pad::Minus => return pf(b'S'),
                _ => {}
            }
        }
        if m.app_keypad {
            return match p {
                Pad::Divide if self.style == Style::IbmPc => pf(b'Q'),
                Pad::Multiply if self.style == Style::IbmPc => pf(b'R'),
                Pad::Minus if self.style == Style::IbmPc => pf(b'S'),
                Pad::Plus => app(if mods.extend { b'm' } else { b'l' }),
                Pad::Decimal => app(b'n'),
                Pad::Enter => app(b'M'),
                Pad::Digit(d @ 0..=9) => app(b'p' + d),
                _ => None,
            };
        }
        // Numeric mode.
        let ch = |c: u8| Some(vec![c]);
        match p {
            Pad::Divide => ch(b'/'),
            Pad::Multiply => ch(b'*'),
            Pad::Minus => ch(b'-'),
            Pad::Plus => ch(b'+'),
            Pad::Enter => Some(if m.newline { vec![0x0D, 0x0A] } else { vec![0x0D] }),
            Pad::Decimal | Pad::Digit(_) => {
                // IBM PC style: numerals when Num Lock is on xor Shift is held; otherwise the editing keys.
                let numerals = self.style == Style::Vt || (self.num_lock != mods.shift);
                if numerals {
                    return match p {
                        Pad::Decimal => ch(b'.'),
                        Pad::Digit(d @ 0..=9) => ch(b'0' + d),
                        _ => None,
                    };
                }
                match p {
                    Pad::Decimal => ch(0x7F),
                    Pad::Digit(0) => Some(Self::csi(m, "2~")),
                    Pad::Digit(1) => Some(Self::csi(m, "4~")),
                    Pad::Digit(2) => Some(Self::csi(m, "B")),
                    Pad::Digit(3) => Some(Self::csi(m, "6~")),
                    Pad::Digit(4) => Some(Self::csi(m, "D")),
                    Pad::Digit(5) => None,
                    Pad::Digit(6) => Some(Self::csi(m, "C")),
                    Pad::Digit(7) => Some(Self::csi(m, "H")),
                    Pad::Digit(8) => Some(Self::csi(m, "A")),
                    Pad::Digit(9) => Some(Self::csi(m, "5~")),
                    _ => None,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(kb: &mut Keyboard, t: &Terminal, key: Key, mods: Mods) -> Output {
        kb.translate(&KeyEvent::new(key, mods), t)
    }

    fn bytes(o: Output) -> Vec<u8> {
        match o {
            Output::Send(b) => b,
            other => panic!("expected Send, got {other:?}"),
        }
    }

    const NONE: Mods = Mods { shift: false, ctrl: false, alt: false, extend: false };
    const SHIFT: Mods = Mods { shift: true, ctrl: false, alt: false, extend: false };
    const CTRL: Mods = Mods { shift: false, ctrl: true, alt: false, extend: false };
    const EXTEND: Mods = Mods { shift: false, ctrl: false, alt: false, extend: true };

    #[test]
    fn arrows_follow_decckm() {
        let mut kb = Keyboard::default();
        let mut t = Terminal::new();
        assert_eq!(bytes(send(&mut kb, &t, Key::Up, NONE)), b"\x1b[A");
        t.feed(b"\x1b[?1h");
        assert_eq!(bytes(send(&mut kb, &t, Key::Up, NONE)), b"\x1bOA");
        assert_eq!(bytes(send(&mut kb, &t, Key::Left, SHIFT)), b"\x1b[1;2D", "modified keys use CSI");
        t.feed(b"\x1b[?2l");
        assert_eq!(bytes(send(&mut kb, &t, Key::Down, NONE)), b"\x1bB", "VT52 mode");
    }

    #[test]
    fn eight_bit_controls_after_s8c1t() {
        let mut kb = Keyboard::default();
        let t = {
            let mut t = Terminal::new();
            t.feed(b"\x1b G");
            t
        };
        assert_eq!(bytes(send(&mut kb, &t, Key::Up, NONE)), b"\x9bA");
        assert_eq!(bytes(send(&mut kb, &t, Key::F(6), NONE)), b"\x9b17~");
    }

    #[test]
    fn function_and_editing_keys() {
        let mut kb = Keyboard::default();
        let t = Terminal::new();
        assert_eq!(bytes(send(&mut kb, &t, Key::F(1), NONE)), b"\x1b[11~", "F1 sends a sequence in IBM PC style");
        assert_eq!(bytes(send(&mut kb, &t, Key::F(12), NONE)), b"\x1b[24~");
        assert_eq!(bytes(send(&mut kb, &t, Key::F(1), EXTEND)), b"\x1b[23~", "Caps Lock/F1 is F11");
        assert_eq!(bytes(send(&mut kb, &t, Key::F(10), EXTEND)), b"\x1b[34~", "Caps Lock/F10 is F20");
        // Table 8-3.
        assert_eq!(bytes(send(&mut kb, &t, Key::Insert, NONE)), b"\x1b[2~");
        // The editing keys are the VT ones in both styles, not Table 8-3's DEL and CSI H.
        assert_eq!(bytes(send(&mut kb, &t, Key::Home, NONE)), b"\x1b[1~", "Find");
        assert_eq!(bytes(send(&mut kb, &t, Key::Delete, NONE)), b"\x1b[3~", "Remove");
        assert_eq!(bytes(send(&mut kb, &t, Key::End, NONE)), b"\x1b[4~", "Select");
        assert_eq!(bytes(send(&mut kb, &t, Key::PageUp, NONE)), b"\x1b[5~", "Prev Screen");
        assert_eq!(bytes(send(&mut kb, &t, Key::PageDown, NONE)), b"\x1b[6~", "Next Screen");
        let mut vt = Keyboard::new(Style::Vt);
        assert_eq!(bytes(send(&mut vt, &t, Key::Delete, NONE)), b"\x1b[3~");
        assert_eq!(bytes(send(&mut vt, &t, Key::Home, NONE)), b"\x1b[1~");
        assert_eq!(bytes(send(&mut vt, &t, Key::F(6), NONE)), b"\x1b[17~");
    }

    #[test]
    fn vt_style_f1_to_f5_are_local_and_f13_to_f15_are_the_top_row_keys() {
        let mut vt = Keyboard::new(Style::Vt);
        let t = Terminal::new();
        assert_eq!(send(&mut vt, &t, Key::F(1), NONE), Output::Local(LocalFunction::Hold));
        assert_eq!(send(&mut vt, &t, Key::F(3), NONE), Output::Local(LocalFunction::SetUp));
        assert_eq!(send(&mut vt, &t, Key::F(3), CTRL), Output::Local(LocalFunction::HardReset));
        assert_eq!(send(&mut vt, &t, Key::F(5), SHIFT), Output::Local(LocalFunction::Disconnect));
        assert_eq!(bytes(send(&mut vt, &t, Key::PrintScreen, NONE)), b"\x1b[25~", "F13");
        assert_eq!(bytes(send(&mut vt, &t, Key::Pause, NONE)), b"\x1b[28~", "F15");
        let mut pc = Keyboard::default();
        assert_eq!(send(&mut pc, &t, Key::PrintScreen, NONE), Output::Local(LocalFunction::Print));
        assert_eq!(send(&mut pc, &t, Key::ScrollLock, NONE), Output::Local(LocalFunction::Hold));
        assert_eq!(send(&mut pc, &t, Key::PrintScreen, EXTEND), Output::Local(LocalFunction::SetUp));
        assert_eq!(send(&mut pc, &t, Key::Pause, EXTEND), Output::Local(LocalFunction::Break));
    }

    #[test]
    fn control_codes_table_8_12() {
        let mut kb = Keyboard::default();
        let t = Terminal::new();
        for (c, code) in [(' ', 0u8), ('a', 1), ('z', 26), ('[', 0x1B), ('\\', 0x1C), (']', 0x1D), ('6', 0x1E), ('7', 0x1F), ('8', 0x7F)] {
            let ev = KeyEvent { key: Key::Char(c), mods: CTRL, text: None };
            assert_eq!(bytes(kb.translate(&ev, &t)), vec![code], "Ctrl {c:?}");
        }
        assert_eq!(bytes(send(&mut kb, &t, Key::Tab, CTRL)), b"\t", "Ctrl Tab is HT");
        assert_eq!(bytes(send(&mut kb, &t, Key::Enter, CTRL)), b"\r", "Ctrl Enter is Enter alone");
        assert_eq!(bytes(send(&mut kb, &t, Key::Delete, CTRL)), b"\x18", "Ctrl Delete is CAN");
        assert_eq!(bytes(send(&mut kb, &t, Key::Tab, SHIFT)), b"\x1b[Z", "Shift Tab is CBT");
    }

    #[test]
    fn backarrow_and_enter_follow_modes() {
        let mut kb = Keyboard::default();
        let mut t = Terminal::new();
        assert_eq!(bytes(send(&mut kb, &t, Key::Backspace, NONE)), b"\x7f", "DECBKM reset: delete");
        t.feed(b"\x1b[?67h");
        assert_eq!(bytes(send(&mut kb, &t, Key::Backspace, NONE)), b"\x08");
        assert_eq!(bytes(send(&mut kb, &t, Key::Enter, NONE)), b"\r");
        t.feed(b"\x1b[20h");
        assert_eq!(bytes(send(&mut kb, &t, Key::Enter, NONE)), b"\r\n", "LNM");
    }

    #[test]
    fn keyboard_action_mode_locks_the_keyboard_but_not_local_functions() {
        let mut vt = Keyboard::new(Style::Vt);
        let t = {
            let mut t = Terminal::new();
            t.feed(b"\x1b[2h");
            t
        };
        assert_eq!(send(&mut vt, &t, Key::Up, NONE), Output::None);
        assert_eq!(vt.translate(&KeyEvent::typed('a'), &t), Output::None);
        assert_eq!(send(&mut vt, &t, Key::F(3), NONE), Output::Local(LocalFunction::SetUp));
    }

    #[test]
    fn typed_text_is_encoded_in_the_keyboard_character_set() {
        let t = Terminal::new();
        let mut kb = Keyboard::default();
        assert_eq!(bytes(kb.translate(&KeyEvent::typed('a'), &t)), b"a");
        assert_eq!(bytes(kb.translate(&KeyEvent::typed('é'), &t)), vec![0xE9]);
        assert_eq!(kb.translate(&KeyEvent::typed('Ж'), &t), Output::None, "not in the keyboard set");
        kb.charset = KeyboardCharset::DecMultinational;
        assert_eq!(bytes(kb.translate(&KeyEvent::typed('Œ'), &t)), vec![0xD7]);
        assert_eq!(kb.translate(&KeyEvent::typed('×'), &t), Output::None, "DEC MCS has no multiplication sign");
    }

    #[test]
    fn numeric_keypad_tables_8_4_and_8_5() {
        let t_num = Terminal::new();
        let mut t_app = Terminal::new();
        t_app.feed(b"\x1b=");
        // VT style, application mode (Table 8-4).
        let mut vt = Keyboard::new(Style::Vt);
        assert_eq!(bytes(send(&mut vt, &t_app, Key::Keypad(Pad::Digit(7)), NONE)), b"\x1bOw");
        assert_eq!(bytes(send(&mut vt, &t_app, Key::Keypad(Pad::Plus), NONE)), b"\x1bOl");
        assert_eq!(bytes(send(&mut vt, &t_app, Key::Keypad(Pad::Plus), EXTEND)), b"\x1bOm");
        assert_eq!(bytes(send(&mut vt, &t_app, Key::Keypad(Pad::Enter), NONE)), b"\x1bOM");
        assert_eq!(bytes(send(&mut vt, &t_app, Key::Keypad(Pad::Multiply), NONE)), b"\x1bOR", "PF3");
        // VT style numeric mode: numerals, PF keys still SS3.
        assert_eq!(bytes(send(&mut vt, &t_num, Key::Keypad(Pad::Digit(7)), NONE)), b"7");
        assert_eq!(bytes(send(&mut vt, &t_num, Key::Keypad(Pad::Divide), NONE)), b"\x1bOQ");
        assert_eq!(bytes(send(&mut vt, &t_num, Key::Pf(1), NONE)), b"\x1bOP", "PF1");
        // IBM PC style, numeric mode (Table 8-5): Num Lock off gives the editing keys.
        let mut pc = Keyboard { num_lock: false, ..Keyboard::default() };
        assert_eq!(bytes(send(&mut pc, &t_num, Key::Keypad(Pad::Digit(8)), NONE)), b"\x1b[A");
        assert_eq!(bytes(send(&mut pc, &t_num, Key::Keypad(Pad::Digit(9)), NONE)), b"\x1b[5~");
        assert_eq!(bytes(send(&mut pc, &t_num, Key::Keypad(Pad::Digit(7)), NONE)), b"\x1b[H");
        assert_eq!(bytes(send(&mut pc, &t_num, Key::Keypad(Pad::Decimal), NONE)), b"\x7f");
        assert_eq!(bytes(send(&mut pc, &t_num, Key::Keypad(Pad::Digit(8)), SHIFT)), b"8", "Shift gives numerals");
        pc.num_lock = true;
        assert_eq!(bytes(send(&mut pc, &t_num, Key::Keypad(Pad::Digit(8)), NONE)), b"8");
        assert_eq!(bytes(send(&mut pc, &t_num, Key::Keypad(Pad::Digit(8)), SHIFT)), b"\x1b[A");
        // IBM PC style, application mode: VT sequences.
        assert_eq!(bytes(send(&mut pc, &t_app, Key::Keypad(Pad::Digit(1)), NONE)), b"\x1bOq");
        // VT52 application keypad.
        let mut t52 = Terminal::new();
        t52.feed(b"\x1b[?2l\x1b=");
        assert_eq!(bytes(send(&mut pc, &t52, Key::Keypad(Pad::Digit(0)), NONE)), b"\x1b?p");
    }

    #[test]
    fn escape_is_the_do_key_unless_told_otherwise() {
        let mut kb = Keyboard::default();
        let mut t = Terminal::new();
        assert_eq!(bytes(send(&mut kb, &t, Key::Escape, NONE)), b"\x1b[29~", "DO is F16");
        assert_eq!(bytes(send(&mut kb, &t, Key::Escape, SHIFT)), b"\x1b[29;2~");
        assert_eq!(bytes(kb.translate(&KeyEvent::new(Key::Char('['), CTRL), &t)), b"\x1b", "Ctrl+[ is still ESC");
        // A DECUDK definition of F16 (key 29) is what DO sends.
        t.feed(b"\x1bP1;1;1|29/6F6B\x1b\\");
        assert_eq!(bytes(send(&mut kb, &t, Key::Escape, NONE)), b"ok");
        // A DECPFK definition of the Escape key's own station (110) wins over that.
        t.feed(b"\x1bP\"x110/1/100/5A/0\x1b\\");
        assert_eq!(bytes(send(&mut kb, &t, Key::Escape, NONE)), b"Z");
        kb.escape_is_do = false;
        let t = Terminal::new();
        assert_eq!(bytes(send(&mut kb, &t, Key::Escape, NONE)), b"\x1b");
    }

    #[test]
    fn pf_keys_send_the_same_in_every_mode_and_can_be_programmed() {
        let mut t = Terminal::new();
        for style in [Style::Vt, Style::IbmPc] {
            let mut kb = Keyboard::new(style);
            for (n, fin) in [(1u8, b'P'), (2, b'Q'), (3, b'R'), (4, b'S')] {
                assert_eq!(bytes(send(&mut kb, &t, Key::Pf(n), NONE)), vec![0x1B, b'O', fin], "{style:?} PF{n}");
            }
        }
        let mut kb = Keyboard::default();
        t.feed(b"\x1b=");
        assert_eq!(bytes(send(&mut kb, &t, Key::Pf(2), SHIFT)), b"\x1bOQ", "modifiers do not change PF keys");
        t.feed(b"\x1b G");
        assert_eq!(bytes(send(&mut kb, &t, Key::Pf(4), NONE)), b"\x8fS", "S8C1T");
        let mut t52 = Terminal::new();
        t52.feed(b"\x1b[?2l");
        assert_eq!(bytes(send(&mut kb, &t52, Key::Pf(1), NONE)), b"\x1bP", "VT52 mode");
        // Stations 90, 95, 100 and 105, so DECPFK can reprogram them.
        let mut t = Terminal::new();
        t.feed(b"\x1bP\"x100/1/100/4142/0\x1b\\");
        assert_eq!(bytes(send(&mut kb, &t, Key::Pf(3), NONE)), b"AB");
    }

    #[test]
    fn udk_and_decpfk_override_the_defaults() {
        let mut kb = Keyboard::new(Style::Vt);
        let mut t = Terminal::new();
        // F6 (key 17) unshifted -> "ls\r".
        t.feed(b"\x1bP1;1;1|17/6C730D\x1b\\");
        assert_eq!(bytes(send(&mut kb, &t, Key::F(6), NONE)), b"ls\r");
        // The local function keys can be redefined: F1 (key 11).
        t.feed(b"\x1bP1;1;1|11/41\x1b\\");
        assert_eq!(bytes(send(&mut kb, &t, Key::F(1), NONE)), b"A");
        // DECPFK: make the Up arrow (station 83) inoperative, and Home (80) a local Set-Up key.
        t.feed(b"\x1bP\"x83/1/0;80/1/3\x1b\\");
        assert_eq!(send(&mut kb, &t, Key::Up, NONE), Output::None);
        assert_eq!(send(&mut kb, &t, Key::Home, NONE), Output::Local(LocalFunction::SetUp));
        // A local-direction UDS is echoed to the screen, not sent.
        t.feed(b"\x1bP\"x84/1/100/6869/1\x1b\\");
        assert_eq!(send(&mut kb, &t, Key::Down, NONE), Output::Echo(b"hi".to_vec()));
    }

    #[test]
    fn station_numbers_follow_figure_8_6() {
        assert_eq!(Keyboard::station(Key::F(1)), Some(112));
        assert_eq!(Keyboard::station(Key::F(12)), Some(123));
        assert_eq!(Keyboard::station(Key::Up), Some(83));
        assert_eq!(Keyboard::station(Key::Char('a')), None);
    }

    #[test]
    fn local_function_numbers_round_trip() {
        for n in 0..200 {
            if let Some(f) = LocalFunction::from_number(n) {
                assert_eq!(f.number(), n);
            }
        }
    }
}
