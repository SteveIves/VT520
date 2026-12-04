# Keyboard

The `vt520-keyboard` crate turns key events into host bytes (manual chapter 8: key stations, Ctrl
table 8-12, keypad tables 8-4/8-5, DECCKM/DECBKM/LNM/KAM, VT and IBM PC styles). Programmed keys
(DECUDK, DECPFK) take priority over the defaults. `vt520/src/input.rs` maps egui events to it.

## What the app sends

- Typed characters come from egui `Text` events, so Shift, AltGr and dead keys are the OS's.
- Named keys and Ctrl combinations come from `Key` events.
- **Extend** (Caps Lock held, manual 8.6.4) is **Ctrl+Shift on a function key**.
- **The editing keys are the VT ones, in both keyboard styles:** Home is Find (`CSI 1~`), Insert is
  Insert Here (`CSI 2~`), Delete is Remove (`CSI 3~`), End is Select (`CSI 4~`), Page Up is Prev
  Screen (`CSI 5~`), Page Down is Next Screen (`CSI 6~`). Manual Table 8-3 has the IBM PC style send
  DEL for Delete and `CSI H` for Home; the project deliberately does not. Ctrl+Delete is still CAN.
- **Escape is the DO key** (F16, `CSI 29~`), because the PC keyboard has no DO key. This is a stopgap
  until keys can be remapped (`Keyboard::escape_is_do`). It means Escape no longer sends ESC, which
  vi and readline's Meta prefix want: **Ctrl+[ still sends ESC**. A DECUDK definition of F16 is what
  Escape sends; a DECPFK definition of the Escape key (station 110) beats that. In VT52 mode DO sends
  nothing, so Escape does nothing there. A disconnected tab and the password prompts still take
  Escape themselves, before it reaches the keyboard mapping.
- **Ctrl+Insert and Shift+Delete** send Insert Here and Remove with the modifier (`CSI 2;5~`,
  `CSI 3;2~`). On Windows, egui-winit would read them as copy and cut, so the message hook takes them.
  **Shift+Insert** pastes. (Ctrl+C and Ctrl+X still send their control characters; copying is done by
  selecting text with the mouse.)
- **F13 to F20** are **Alt+F3 to Alt+F10** (Ctrl+Shift+F1 to F10 reach F11 to F20 too). Alt on F1, F2,
  F11 and F12 is an ordinary modifier. Shift and Ctrl are kept, so Shift+Alt+F3 is Shift+F13.
- **PF1 to PF4** are the top row of the numeric keypad: **Num Lock, `/`, `*`, `-`**. They send
  `SS3 P/Q/R/S` in every mode (VT52 mode: `ESC P/Q/R/S`), and DECPFK can reprogram them (stations
  90, 95, 100, 105). While a connected terminal has the keyboard the app keeps the real Num Lock on,
  so the keypad is numeric, and puts it back as it found it when the terminal loses the keyboard.
- **The rest of the numeric keypad** (digits, `.`, `+` and Enter) is sent as keypad keys, so it follows
  DECKPAM/DECKPNM (Table 8-4/8-5): digits and CR in numeric mode, `SS3 p`..`y`, `n`, `l`, `M` in application
  mode. The keypad's Enter is a different key from the main Enter (RETURN), which always sends CR. On
  Windows the message hook does this (see below); on Linux and macOS `keytap.rs` does.
- **Shift+Page Up / Shift+Page Down** scroll the scroll-back and are not sent to the host. Any other key
  returns the view to the bottom.
- Ctrl+C, Ctrl+X reach the host as control characters. Selecting text with the mouse copies it (see `selection.rs`).
  Ctrl+V pastes. Ctrl+PageUp / Ctrl+PageDown switch tabs.

## How the Windows-only keys get in

egui has no Num Lock key, cannot tell the keypad from the main block, and Windows closes the window on
Alt+F4 before egui hears about it. `vt520/src/winkeys.rs` hooks the winit message loop
(`with_msg_hook`), consumes those messages and queues events for the app instead.

This applies only while the keyboard belongs to a **connected terminal**: the Terminal view, no
dialog open, the window focused, and the active tab connected. Everywhere else (the Profiles view,
dialogs, a disconnected tab, another window in front) the hook passes every message through, so
Alt+F4 closes the window and Num Lock is Num Lock, and Num Lock is put back as it was. In a
connected terminal **Alt+F4 does not close the window** (it is F14); use the close button.

Windows toggles Num Lock before any window is sent the key, so the message hook alone could only
toggle it back, which anything watching the lock (a laptop's on-screen display, say) reports as a
flicker of off and on. So while a connected terminal has the keyboard there is also a **low-level
keyboard hook** (`WH_KEYBOARD_LL`) that swallows the user's Num Lock press before the system acts on
it: the lock never changes and the press becomes PF1. It is removed again when the terminal loses the
keyboard, because it is called for every key typed in the session. Anything that reads the key some
other way (raw input, firmware) can still see the press. If the hook cannot be installed, the
toggle-it-back path is the fallback.

## Limitations

- egui cannot see Caps Lock and cannot tell the keypad from the main block. On Windows the message hook
  reads the keypad by virtual key: with Num Lock on (which the app keeps) the digits, `.` and `+` have
  their own virtual keys, and the keypad's Enter is `VK_RETURN` with the extended bit set in `lParam`.
  Shift+keypad digit is not handled: with Num Lock on Windows turns it into the navigation keys
  (Home, End, ...), which arrive as those keys.
- On Linux and macOS there is no message hook. `vt520/src/keytap.rs` wraps eframe's winit
  application instead (the app runs on its own event loop there) and reads winit's physical keys,
  which carry the keypad position, under the same "connected terminal has the keyboard" rule. It
  gives PF1 to PF4 (a Mac's Clear key stands in for Num Lock), Alt/Option+F3..F10 as F13..F20, and
  reads the whole keypad by physical key, so it stays numeric whatever the Num Lock state (which
  cannot be set from there, and which the PF1 press toggles on X11 and Wayland). The keypad
  follows DECKPAM and Table 8-5 there as on Windows.
  The desktop may take Alt+F-keys first (window managers use Alt+F2, Alt+F4 and others), and a
  laptop with no keypad has no PF keys at all. Not yet run on either platform.
- Ctrl+keypad `*` and `+` (pan up/down, Table 8-6) are unreachable, because `*` is PF3.
- egui has no PrintScreen, Scroll Lock or Pause keys. Hold, Print, Break and Set-Up are reached
  through F-keys per the VT style table, or the Set-Up button.
- The format of DECFNK modifier sequences is assumed to be `CSI n ; m ~` (`TODO(verify)`).
- Not implemented: DEC compose sequences, the Caps Lock function, DECKPM, DECSMKR.
