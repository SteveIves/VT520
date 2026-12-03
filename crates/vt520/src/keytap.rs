//! The keys egui cannot see, on every platform but Windows (which has its own hook, `winkeys`).
//!
//! egui-winit throws away which key was pressed and where: the keypad looks like the main block and
//! Num Lock does not exist. winit's own keyboard events still carry the physical key, so this
//! wraps eframe's winit application, looks at each key event first and, while a connected terminal
//! has the keyboard (`winkeys::set_active`), consumes the ones below and queues events for the app:
//!
//! - Num Lock, keypad `/`, `*` and `-` are PF1 to PF4. On a Mac, which has no Num Lock, the Clear key
//!   in its place is PF1.
//! - Alt (Option) + F3 to F10 are F13 to F20, when the desktop does not take those keys first.
//! - The rest of the keypad is read by physical key, so it stays numeric whatever the Num Lock state
//!   (which cannot be set from here, and which the PF1 press toggles on X11 and Wayland).

// Compiled everywhere so the tests run everywhere; only non-Windows builds use it.
#![cfg_attr(windows, allow(dead_code))]

use crate::input::function_event;
use eframe::EframeWinitApplication;
use vt520_keyboard::{Key, KeyEvent, Mods, Pad};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, StartCause, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};

/// The event a physical key stands for, or `None` to leave it to egui.
pub fn classify(code: KeyCode, mods: ModifiersState) -> Option<KeyEvent> {
    use KeyCode::*;
    let m = Mods { shift: mods.shift_key(), ctrl: mods.control_key(), alt: mods.alt_key(), extend: false };
    let pad = |p| Some(KeyEvent::new(Key::Keypad(p), m));
    let pf = |n| Some(KeyEvent::new(Key::Pf(n), m));
    match code {
        NumLock => pf(1),
        NumpadDivide => pf(2),
        NumpadMultiply => pf(3),
        NumpadSubtract => pf(4),
        Numpad0 => pad(Pad::Digit(0)),
        Numpad1 => pad(Pad::Digit(1)),
        Numpad2 => pad(Pad::Digit(2)),
        Numpad3 => pad(Pad::Digit(3)),
        Numpad4 => pad(Pad::Digit(4)),
        Numpad5 => pad(Pad::Digit(5)),
        Numpad6 => pad(Pad::Digit(6)),
        Numpad7 => pad(Pad::Digit(7)),
        Numpad8 => pad(Pad::Digit(8)),
        Numpad9 => pad(Pad::Digit(9)),
        NumpadDecimal => pad(Pad::Decimal),
        NumpadAdd => pad(Pad::Plus),
        NumpadEnter => pad(Pad::Enter),
        F3 | F4 | F5 | F6 | F7 | F8 | F9 | F10 if mods.alt_key() => {
            let n = match code {
                F3 => 3,
                F4 => 4,
                F5 => 5,
                F6 => 6,
                F7 => 7,
                F8 => 8,
                F9 => 9,
                _ => 10,
            };
            Some(function_event(n, m.shift, m.ctrl, true))
        }
        _ => None,
    }
}

/// eframe's application with the key tap in front of it.
pub struct KeyTap<'a> {
    inner: EframeWinitApplication<'a>,
    mods: ModifiersState,
}

impl<'a> KeyTap<'a> {
    pub fn new(inner: EframeWinitApplication<'a>) -> Self {
        KeyTap { inner, mods: ModifiersState::empty() }
    }
}

impl ApplicationHandler<eframe::UserEvent> for KeyTap<'_> {
    fn new_events(&mut self, el: &ActiveEventLoop, cause: StartCause) {
        self.inner.new_events(el, cause);
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.inner.resumed(el);
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: eframe::UserEvent) {
        self.inner.user_event(el, event);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: winit::window::WindowId, event: WindowEvent) {
        match &event {
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event: ke, is_synthetic: false, .. } if crate::winkeys::is_active() => {
                if let PhysicalKey::Code(code) = ke.physical_key {
                    if let Some(ev) = classify(code, self.mods) {
                        if ke.state == ElementState::Pressed {
                            crate::winkeys::queue(ev);
                        }
                        return;
                    }
                }
            }
            _ => {}
        }
        self.inner.window_event(el, id, event);
    }

    fn device_event(&mut self, el: &ActiveEventLoop, id: winit::event::DeviceId, event: winit::event::DeviceEvent) {
        self.inner.device_event(el, id, event);
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.inner.about_to_wait(el);
    }

    fn suspended(&mut self, el: &ActiveEventLoop) {
        self.inner.suspended(el);
    }

    fn exiting(&mut self, el: &ActiveEventLoop) {
        self.inner.exiting(el);
    }

    fn memory_warning(&mut self, el: &ActiveEventLoop) {
        self.inner.memory_warning(el);
    }
}

/// Run the app on our own event loop, so the tap can sit in front of eframe.
pub fn run(options: eframe::NativeOptions, creator: eframe::AppCreator<'_>) -> eframe::Result {
    let event_loop = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event().build()?;
    let mut app = KeyTap::new(eframe::create_native("VT520", options, creator, &event_loop));
    event_loop.run_app(&mut app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keypads_top_row_is_pf1_to_pf4_and_the_rest_is_numeric() {
        let none = ModifiersState::empty();
        let key = |c| classify(c, none).unwrap().key;
        assert_eq!(key(KeyCode::NumLock), Key::Pf(1));
        assert_eq!(key(KeyCode::NumpadDivide), Key::Pf(2));
        assert_eq!(key(KeyCode::NumpadMultiply), Key::Pf(3));
        assert_eq!(key(KeyCode::NumpadSubtract), Key::Pf(4));
        assert_eq!(key(KeyCode::Numpad7), Key::Keypad(Pad::Digit(7)));
        assert_eq!(key(KeyCode::NumpadEnter), Key::Keypad(Pad::Enter));
        assert_eq!(key(KeyCode::NumpadAdd), Key::Keypad(Pad::Plus));
        assert_eq!(key(KeyCode::NumpadDecimal), Key::Keypad(Pad::Decimal));
        // The main block is left to egui.
        assert!(classify(KeyCode::Slash, none).is_none());
        assert!(classify(KeyCode::Digit7, none).is_none());
        assert!(classify(KeyCode::Minus, none).is_none());
    }

    #[test]
    fn alt_f3_to_f10_are_f13_to_f20() {
        let alt = ModifiersState::ALT;
        assert_eq!(classify(KeyCode::F3, alt).unwrap().key, Key::F(13));
        assert_eq!(classify(KeyCode::F4, alt).unwrap().key, Key::F(14));
        assert_eq!(classify(KeyCode::F10, alt).unwrap().key, Key::F(20));
        assert!(!classify(KeyCode::F10, alt).unwrap().mods.alt);
        assert!(classify(KeyCode::F5, ModifiersState::empty()).is_none(), "plain F5 is egui's");
        assert!(classify(KeyCode::F1, alt).is_none(), "Alt+F1 stays a modified F1 in egui");
        let shifted = classify(KeyCode::F3, alt | ModifiersState::SHIFT).unwrap();
        assert!(shifted.mods.shift);
    }
}
