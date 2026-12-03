//! Translating egui input events into the keyboard crate's events.
//!
//! Typed characters arrive as `Text` events (the OS has applied Shift, AltGr and dead keys). Named
//! keys and Ctrl combinations arrive as `Key` events. egui cannot see Caps Lock or tell the keypad
//! from the main block, so the "extend" modifier is Ctrl+Shift on a function key, and the keypad is
//! reached through the main-row keys only.

use eframe::egui::{self, Key as EK, Modifiers};
use vt520_keyboard::{Key, KeyEvent, Mods};

fn function_number(k: EK) -> Option<u8> {
    use EK::*;
    Some(match k {
        F1 => 1, F2 => 2, F3 => 3, F4 => 4, F5 => 5, F6 => 6, F7 => 7, F8 => 8, F9 => 9, F10 => 10,
        F11 => 11, F12 => 12, F13 => 13, F14 => 14, F15 => 15, F16 => 16, F17 => 17, F18 => 18,
        F19 => 19, F20 => 20,
        _ => return None,
    })
}

/// The character a key produces unshifted, for the keys that matter with Ctrl held.
fn ctrl_char(k: EK) -> Option<char> {
    use EK::*;
    Some(match k {
        A => 'a', B => 'b', C => 'c', D => 'd', E => 'e', F => 'f', G => 'g', H => 'h', I => 'i',
        J => 'j', K => 'k', L => 'l', M => 'm', N => 'n', O => 'o', P => 'p', Q => 'q', R => 'r',
        S => 's', T => 't', U => 'u', V => 'v', W => 'w', X => 'x', Y => 'y', Z => 'z',
        Space => ' ',
        OpenBracket => '[',
        CloseBracket => ']',
        Backslash => '\\',
        Num2 => '2',
        Num6 => '6',
        Minus => '-',
        _ => return None,
    })
}

/// A function key press on the PC keyboard. A VT has twenty function keys and a PC only twelve, so
/// Alt+F3 to Alt+F10 are F13 to F20 (the Alt is used up); Ctrl+Shift on F1 to F10 is the "extend"
/// modifier, which reaches F11 to F20 as well. Alt on any other function key is a modifier.
pub fn function_event(n: u8, shift: bool, ctrl: bool, alt: bool) -> KeyEvent {
    if alt && (3..=10).contains(&n) {
        return KeyEvent::new(Key::F(n + 10), Mods { shift, ctrl, alt: false, extend: false });
    }
    if ctrl && shift {
        return KeyEvent::new(Key::F(n), Mods { shift: false, ctrl: false, alt, extend: true });
    }
    KeyEvent::new(Key::F(n), Mods { shift, ctrl, alt, extend: false })
}

/// Map a key press. Returns `None` for keys that are handled as text or are not terminal keys.
pub fn key_event(key: EK, m: Modifiers) -> Option<KeyEvent> {
    let mods = Mods { shift: m.shift, ctrl: m.ctrl, alt: m.alt, extend: false };
    let named = match key {
        EK::Enter => Key::Enter,
        EK::Tab => Key::Tab,
        EK::Backspace => Key::Backspace,
        EK::Escape => Key::Escape,
        EK::Delete => Key::Delete,
        EK::Insert => Key::Insert,
        EK::Home => Key::Home,
        EK::End => Key::End,
        EK::PageUp => Key::PageUp,
        EK::PageDown => Key::PageDown,
        EK::ArrowUp => Key::Up,
        EK::ArrowDown => Key::Down,
        EK::ArrowLeft => Key::Left,
        EK::ArrowRight => Key::Right,
        k => {
            if let Some(n) = function_number(k) {
                return Some(function_event(n, m.shift, m.ctrl, m.alt));
            } else if m.ctrl && !m.alt {
                Key::Char(ctrl_char(k)?)
            } else {
                return None;
            }
        }
    };
    Some(KeyEvent::new(named, mods))
}

/// Events from one frame, in order. Text produced while Ctrl or Alt is held is dropped, because
/// the matching `Key` event already carries it.
pub fn frame_events(events: &[egui::Event]) -> Vec<KeyEvent> {
    let mut out = Vec::new();
    for ev in events {
        match ev {
            egui::Event::Text(t) => {
                for c in t.chars().filter(|c| !c.is_control()) {
                    out.push(KeyEvent::typed(c));
                }
            }
            // egui turns Ctrl+C / Ctrl+X into Copy / Cut events (and Ctrl+V into Paste, which the app
            // handles). With no text selection to copy, the host should see the control characters.
            egui::Event::Copy => out.push(KeyEvent::new(Key::Char('c'), Mods { ctrl: true, ..Mods::default() })),
            egui::Event::Cut => out.push(KeyEvent::new(Key::Char('x'), Mods { ctrl: true, ..Mods::default() })),
            egui::Event::Key { key, pressed: true, modifiers, .. } => {
                if modifiers.ctrl && matches!(key, EK::C | EK::X | EK::V) {
                    continue; // already delivered as Copy / Cut / Paste
                }
                if let Some(e) = key_event(*key, *modifiers) {
                    out.push(e);
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> Modifiers {
        Modifiers::NONE
    }

    #[test]
    fn named_keys() {
        assert_eq!(key_event(EK::Enter, none()).unwrap().key, Key::Enter);
        assert_eq!(key_event(EK::ArrowUp, none()).unwrap().key, Key::Up);
        assert_eq!(key_event(EK::F5, none()).unwrap().key, Key::F(5));
        assert!(key_event(EK::A, none()).is_none(), "plain letters come through Text");
    }

    #[test]
    fn ctrl_letters_become_char_keys_with_ctrl() {
        let e = key_event(EK::C, Modifiers::CTRL).unwrap();
        assert_eq!(e.key, Key::Char('c'));
        assert!(e.mods.ctrl);
        assert_eq!(key_event(EK::Space, Modifiers::CTRL).unwrap().key, Key::Char(' '));
    }

    #[test]
    fn every_ctrl_letter_reaches_the_host_as_its_control_code() {
        use vt520_core::Terminal;
        use vt520_keyboard::{Keyboard, Output};
        let letters = [
            EK::A, EK::B, EK::C, EK::D, EK::E, EK::F, EK::G, EK::H, EK::I, EK::J, EK::K, EK::L, EK::M,
            EK::N, EK::O, EK::P, EK::Q, EK::R, EK::S, EK::T, EK::U, EK::V, EK::W, EK::X, EK::Y, EK::Z,
        ];
        let term = Terminal::new();
        let mut kb = Keyboard::default();
        for (i, k) in letters.into_iter().enumerate() {
            // Windows gives the key event and, for most letters, the control character as text too.
            let events = [
                egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::CTRL },
                egui::Event::Text(char::from(i as u8 + 1).to_string()),
            ];
            let evs = frame_events(&events);
            if matches!(k, EK::C | EK::X | EK::V) {
                continue; // egui reports these as Copy, Cut and Paste
            }
            assert_eq!(evs.len(), 1, "Ctrl+{k:?}");
            assert_eq!(kb.translate(&evs[0], &term), Output::Send(vec![i as u8 + 1]), "Ctrl+{k:?}");
        }
    }

    #[test]
    fn ctrl_shift_on_a_function_key_is_extend() {
        let e = key_event(EK::F1, Modifiers::CTRL | Modifiers::SHIFT).unwrap();
        assert_eq!(e.key, Key::F(1));
        assert!(e.mods.extend && !e.mods.ctrl && !e.mods.shift);
    }

    #[test]
    fn alt_f3_to_f10_are_f13_to_f20() {
        for n in 3..=10u8 {
            let k = [EK::F3, EK::F4, EK::F5, EK::F6, EK::F7, EK::F8, EK::F9, EK::F10][usize::from(n - 3)];
            let e = key_event(k, Modifiers::ALT).unwrap();
            assert_eq!(e.key, Key::F(n + 10), "Alt+F{n}");
            assert!(!e.mods.alt && !e.mods.shift && !e.mods.ctrl && !e.mods.extend);
        }
        // Alt+F1, Alt+F2, Alt+F11 and Alt+F12 stay modified function keys.
        for (k, n) in [(EK::F1, 1), (EK::F2, 2), (EK::F11, 11), (EK::F12, 12)] {
            let e = key_event(k, Modifiers::ALT).unwrap();
            assert_eq!(e.key, Key::F(n));
            assert!(e.mods.alt);
        }
        // Shift survives, so Shift+Alt+F3 is Shift+F13.
        let e = key_event(EK::F3, Modifiers::ALT | Modifiers::SHIFT).unwrap();
        assert_eq!((e.key, e.mods.shift), (Key::F(13), true));
    }

    #[test]
    fn typed_text_becomes_one_event_per_character() {
        let evs = frame_events(&[
            egui::Event::Text("hé".into()),
            egui::Event::Key { key: EK::Enter, physical_key: None, pressed: true, repeat: false, modifiers: none() },
            egui::Event::Key { key: EK::Enter, physical_key: None, pressed: false, repeat: false, modifiers: none() },
        ]);
        assert_eq!(evs.len(), 3);
        assert_eq!(evs[1].text.as_deref(), Some("é"));
        assert_eq!(evs[2].key, Key::Enter);
    }
}
