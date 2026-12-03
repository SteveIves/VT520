# Keyboard

The `vt520-keyboard` crate turns key events into host bytes (manual chapter 8: key stations, Ctrl
table 8-12, keypad tables 8-4/8-5, DECCKM/DECBKM/LNM/KAM, VT and IBM PC styles). Programmed keys
(DECUDK, DECPFK) take priority over the defaults. `vt520/src/input.rs` maps egui events to it.

## What the app sends

- Typed characters come from egui `Text` events, so Shift, AltGr and dead keys are the OS's.
- Named keys and Ctrl combinations come from `Key` events.
- **Extend** (Caps Lock held, manual 8.6.4) is **Ctrl+Shift on a function key**.
- Ctrl+C, Ctrl+X reach the host as control characters (there is no text selection yet).
  Ctrl+V pastes. Ctrl+PageUp / Ctrl+PageDown switch tabs.

## Limitations

- egui cannot see Caps Lock and cannot tell the keypad from the main block, so the numeric keypad
  tables are implemented and tested in the crate but unreachable from the window.
- egui has no PrintScreen, Scroll Lock or Pause keys. Hold, Print, Break and Set-Up are reached
  through F-keys per the VT style table, or the Set-Up button.
- The format of DECFNK modifier sequences is assumed to be `CSI n ; m ~` (`TODO(verify)`).
- Not implemented: DEC compose sequences, the Caps Lock function, DECKPM, DECSMKR.
