# VT520 Emulator

**THIS APPLICATION IS A WORK IN PROGRESS.** It has not reached what I consider to be a releasable
1.0 state yet. Basic functionality is working, but a lot more testing is needed before it should
be used in production scenarios. Feel free to give it a try, and report any problems that you find
as an issue in this repository.

---

A software emulation of the DEC VT520 terminal, written in Rust. It is a tabbed desktop application
that behaves like a VT520 in VT mode (the ASCII emulations and the VT525 colour features are not
included), driven from a PC keyboard, and it connects to modern hosts as well as old ones. Windows
is the first target.

## What it does

- **Terminal emulation.** Follows the VT520 reference manual: VT100 to VT500 conformance levels,
  pages, the host-writable status line, user-defined keys, soft and national character sets,
  double-height and double-width lines, rectangular editing, 80/132 columns, and the PC-keyboard
  mapping. UTF-8 text is decoded too, so box drawing and accents from current hosts display
  correctly.
- **Multiple connections in tabs.** Each tab is an independent terminal. Connect over:
  - **SSH**, using a built-in client (no `ssh` program needed). It shares your `~/.ssh` folder:
    `known_hosts`, `config` host aliases, key files and the ssh-agent, with password and
    keyboard-interactive login. Keys and the agent are tried first. A profile can remember a password,
    kept in the system credential store (Windows Credential Manager, macOS Keychain, or the Linux
    Secret Service) rather than in `profiles.json`; it is only used if the host does not accept a key.
    After you type a password at a prompt and it works, the app offers to remember it (with a "Don't
    ask me again" box, which turns the offer off in that profile's Preferences; the default for new
    profiles is in the default Preferences). Passwords and host-key questions are asked in a dialog or, if you
    prefer, in the terminal itself as PuTTY does.
  - **Telnet**, with option negotiation and window-size reporting.
  - **Serial** ports.
  - **A local shell.**
- **Profiles.** The Profiles tab lists named, saved profiles, each with its own details (host, port
  and user for SSH and Telnet; port, speed, word size, parity and stop bits for a serial line; the
  program for a local shell), its own Set-Up and its own Preferences. Add, rename, copy and delete them
  there. The **+** button opens a list of profiles to start a connection from in a new tab. New profiles
  start as a copy of the defaults, which have their own Set-Up and Preferences pages on the Profiles tab.
- **VT520 Set-Up.** The Set-Up pages (display, general, communications, keyboard, and so on) are
  reproduced for each profile. Changes apply to its open tabs and are saved at once, and the factory
  defaults can be restored. The Set-Up key opens the page for the profile of the current tab.
- **Preferences**, also per profile: how the terminal follows window resizing (scale the font, or
  change rows and columns as PuTTY does), screen colour, a custom TrueType or BDF font, UTF-8 decoding,
  closing tabs when the host disconnects, and logging of host traffic.
- **Everyday conveniences.** Selecting text copies it to the clipboard and right-click pastes.
  When a host drops a connection the tab offers Enter to reconnect or Escape to close it.

Not included: scrollback, colour, and the ASCII-terminal emulations.

## Running it

```
cargo run -p vt520 --release
```

Started from a shell, the app runs on its own and the prompt comes straight back. On Linux and macOS
it re-launches itself in the background to do that; pass `--foreground` to keep it attached to the
shell (useful for seeing its output, and with `cargo run`).

The version is `major.minor.build` (shown in Preferences and by `vt520 --version`). Major and minor are
set by hand in the workspace `Cargo.toml`; the build number is counted automatically in
`build-number.txt` (not tracked by git, so a fresh checkout starts again at 1).

Settings are kept as JSON files in `%APPDATA%\SteveIves\vt520` (`~/.config/SteveIves/vt520` on other
systems): `default-settings.json` and `default-preferences.json` (the defaults new profiles start from)
and `profiles.json` (the saved profiles, each with the Set-Up values that differ from the factory
settings and its Preferences). They are created on first run, with every default written out, so they
are easy to edit by hand. `state.json` is not a setting: it remembers the window's position and size (and
whether it was maximised) and the profile used last, which is selected in the list next time.

## Project layout

| Crate | Purpose |
| --- | --- |
| `vt520-core` | The terminal itself: parser and screen state, with no I/O |
| `vt520-keyboard` | PC key events to VT520 key sequences |
| `vt520-setup` | The Set-Up feature catalogue and settings store |
| `vt520` | The tabbed application (egui), transports, SSH client |
| `vt520-testhost` | A headless host that pipes bytes through the core, for conformance harnesses such as esctest |

Run the tests with `cargo test --workspace`. More detail is in `docs/` (architecture, keyboard,
character sets, esctest results) and `AGENTS.md` (project conventions).

## License

BSD 2-Clause. See `LICENSE.md`.
