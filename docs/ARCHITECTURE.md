# Architecture

- `vt520-setup`: Set-Up feature catalogue (data) and, later, the settings store.
- `vt520-core`: headless terminal. Bytes in; screen snapshot and reply bytes out. No I/O.
- `vt520-keyboard`: PC key events to VT520 sequences.
- `vt520`: tabbed GUI (planned: egui), one terminal per tab, transports behind a trait
  (SSH, Telnet, serial, local ConPTY).
  SSH is the built-in russh client (`ssh.rs`, `ssh_config.rs`). It shares OpenSSH's `~/.ssh` folder:
  `known_hosts` (read, and added to when the user accepts a host key), `config` (Host aliases, HostName,
  User, Port, IdentityFile; no Match/Include/ProxyJump) and the private keys. Login tries the ssh-agent,
  the keys, keyboard-interactive and password. Anything that needs the user is sent to the connect
  dialog as a question.

Profiles (`profiles.rs`, UI in `app/profile_pages.rs` and `settings_ui.rs`). A profile is a name, an
`Endpoint` (what to connect to), its own Set-Up `Settings` and its own `Prefs`. "Connection" means something
actually connected (a tab), never a saved profile. `default-settings.json` and `default-preferences.json`
are the defaults a new profile is copied from (a snapshot, as in PuTTY: later changes to the defaults do not
reach existing profiles; they used to be settings.json and prefs.json and are renamed on start-up).
`profiles.json` stores each profile's Set-Up as the values that differ from the factory settings. A tab keeps
a copy of its profile's `Prefs` and the app refreshes it, and the terminal's config, when the profile is
edited. A local profile's `Program` and `Arguments` (`Endpoint::Local { command, args }`) are split
into words by `transport::split_command_line` (quotes group, backslashes are literal), except that
`Program` goes through `transport::split_program` first: the longest start of the text that is an existing
file is the program, so a path with spaces needs no quotes; arguments with no
program run the default shell (`COMSPEC` or `$SHELL`). `directory` ("Start in") becomes the child's working
directory (`transport::expand_directory`: `~` is home, quotes dropped) and must exist or the connection fails
with a message; the same for every shell, so no per-shell options are needed. A serial line's speed, word size, parity and stop bits are the Set-Up Communications values
(`serial_line`), not separate profile fields; mark and space parity and a separate receive speed have no
equivalent in the serial driver and are not used.

Scroll-back. `vt520-core` keeps the lines a line feed pushes off the top of a whole-screen scroll (first
page, no status line; not insert/delete line, and not a scrolling region that starts below row 1) in
`Core::history`, trailing blank cells trimmed, at most `scrollback_limit` of them (Preference
`scrollback_lines`, default 10,000, capped at 100,000, set on each tab's terminal when it opens and when the
profile is edited). A line is named by a stable line number: `Terminal::scrolled_total()` counts every line
that has ever scrolled off, screen row `r` is line `scrolled_total() + r`, and the number does not change as
the line scrolls into the history, so `selection.rs` selections (line, column) stay on their text while the
view moves or output arrives. `Terminal::cell_at_line` reads either part. The view's distance from the screen
is `Session::scroll_back`, kept on its text as output arrives (`sync_scrollback`, every frame) and reset by
any key or paste; `render::paint_screen` takes it as `view_offset` and hides the cursor when it is not 0. The
wheel, the bar (`scrollbar.rs` has the geometry) and Shift+Page Up/Down are in `app.rs`. Shrinking the window
moves the top lines into the history if the cursor would fall off, and `reset_keeping_size` (a new
connection) first moves the screen's contents there.

`state.rs` keeps `state.json`: the window geometry (tracked every frame, written in `on_exit`; the position is
dropped if it would be off every monitor, checked on Windows only) and the last profile connected, written as
soon as it is used. The profiles list starts with that profile selected.

WSL (`Endpoint::Wsl` / `Target::Wsl`, `wsl.rs`) runs `wsl.exe` on a local PTY like a local shell, with
`--distribution`, `--user` and `--cd` built by `transport::wsl_args` (an empty folder gives `--cd ~`, since
`wsl.exe` would otherwise use the Windows folder the app was started from). `wsl::Wsl` asks `wsl.exe --status`
and `--list --quiet` (UTF-16 output, default distribution first) on a background thread at start-up and on
Refresh, and the UI polls it: the WSL type in the New profile pop-up is disabled until it is ready. Not
verified on a Windows without WSL: it is taken to be absent when `--status` fails and nothing can be listed.

Remembered SSH passwords (`secrets.rs`) live in the system credential store through the `keyring` crate (Windows
Credential Manager, macOS Keychain, Linux Secret Service), never in `profiles.json`, which only has a
`password_saved` flag. A secret is keyed by profile id and stores the user, host and port it was saved for, and
is only returned for those. The SSH login tries agent and key files first, then the remembered password once
(never repeated, so a stale one cannot lock an account), then asks. The lookup runs on the connection thread.
A password the user typed that got them in is left in `Interaction::typed`; the app then asks whether to remember
it (`PasswordOffer`), unless the profile's Preferences have `offer_to_save_password` off (new profiles inherit it from the default
Preferences; the "Don't ask me again" box turns it off), and a stale saved one is offered for replacement the
same way.
Only the Windows store has been run (`cargo test -p vt520 os_store -- --ignored`); the macOS and Linux builds
are untested.

Compatibility testing: esctest (GPL-2.0, run against the emulator through a pty; not copied in),
vttest, and golden tests from the manual's examples. Where esctest's xterm expectations differ from
the VT520 manual, the manual wins.

Operating levels. DECSCL selects level 1 (VT100 mode) or levels 2 to 5; models map to 2 = VT220, 3 = VT320,
4 = VT420, 5 = VT520 (VT420 manual, Appendix C). Level 1 ignores the VT200-series functions listed in the
VT420 manual's Table 4-1: ICH, ECH, DECSED, DECSEL, DECSCA, DECSTR, DECRQSS, DECDLD, DECAUPSS/DECRQUPSS,
S7C1T/S8C1T, LS2/LS3 and the right-hand locking shifts, SS2/SS3, DECNKM and DECSCPP, SGR 22/24/25/27, and
designation of G2/G3 or any set but ASCII, the national sets and DEC Special Graphics. It also clears the
eighth bit of received bytes (not in UTF-8 mode). Tests: `crates/vt520-core/tests/level_gating.rs`.

Terminal ID to host and Emulation mode. The manual lets Set-Up hold any pair, but VT100 mode offers only the VT100-family IDs and VT52 mode only VT52 (`Settings::terminal_ids_for_mode`), and choosing a mode sets the highest ID of its class (VT52, VT102, or VT520: `set_emulation_mode`). A file that pairs them wrongly still announces the mode's own (`effective_terminal_id`), and the core answers DA1 as at most a VT102 at level 1.

ANSI colour is an extension (the VT520 is monochrome; the manual has SGR 30-49 only for the VT525). The core always
stores it: `Attr` is `{ flags, fg, bg }` with `Color::{Default, Indexed, Rgb}`, SGR 30-37, 40-47, 90-107, 39, 49, and
38/48 in `;` and `:` forms are read, and erase, insert, delete and scroll leave blanks with the current background
(background-colour erase, as xterm; DECERA, DECSERA and DECALN excepted). Whether it is shown is the renderer's
`ColorMode` (the `ansi_colors` preference), and hosts only send it for a `TERM` whose terminfo has colour (the
`terminal_type` preference). Tests: `crates/vt520-core/tests/colour.rs`, `crates/vt520/src/palette.rs`.

DECSCL does the hard reset the manual describes but keeps the screen text and the cursor position (a real VT520 clears the
screen). OpenVMS selects its level after printing the welcome and last-login lines, and xterm and PuTTY show them.
A hard reset also keeps a size the window has set (`Core::fitted`) instead of going back to 80x24.
DA1 lists extension 22 (ANSI colour, as the VT525 does) when the `ansi_colors` preference is on (`Terminal::set_reports_colour`),
which is how a host such as OpenVMS can learn that it may use colour; `TODO(verify)` that VMS reads it.

Known deviation from the manual, because real hosts need it: ECH (erase character), ICH, DECSED, DECSEL and
DECSCA work in VT200 mode (level 2) and above, although the VT520 manual lists them as level 4 only. The
VT420 manual (Table 4-1), the VT220 and VT320 manuals ("VT300 mode only") all say only level 1 lacks them.
OpenVMS puts a VT500 into VT200 mode with DECSCL 62 and its menu code then erases pop-ups with ECH;
ignoring it left old menus on screen.

## Status of vt520-core (first cut)
Implemented: DEC state-machine parser (7/8-bit, C1), single/double-width/height line attributes
(cursor limits only, no rendering), pages (24x3, 25x2, 36x2, else 1), margins incl. DECLRMM,
cursor movement, IND/RI/NEL/DECBI/DECFI, ED/EL/DECSED/DECSEL, ECH, ICH/DCH/IL/DL, DECIC/DECDC, SU/SD,
tabs, SGR (mono), SCS/GL/GR/SS, DECSC/DECRC, DECSTR/RIS, DECALN, DECFRA/DECERA/DECSERA/DECCRA, REP,
DA1/DA2/DA3, DSR/CPR/DECXCPR, DECRQM/DECRPM, DECRQSS, DECSCL, DECSLPP, DECSCPP/DECCOLM, VT52 mode.

Not yet: DRCS/DECDLD, DECUDK/DECPFK, NRCS sets, DECRQCRA, DECCARA/DECRARA/DECSACE, DECRQPSR/DECCIR/DECTABSR,
page commands (NP/PP/PPA/PPR/PPB), status line (DECSASD/DECSSDT), ISO guarded areas, printer, OSC titles,
transmit side (keyboard), flow control, sessions.

## Caveat on the tests
`crates/vt520-core/tests/behaviour.rs` encodes expectations taken from the manual and from general VT knowledge.
Passing them shows internal consistency, not conformance to real hardware. Items marked `TODO(verify)` in the
source are guesses to be checked against the manual or a reference.

## esctest
Wired up through `crates/vt520-testhost` and `tools/esctest/`. See docs/ESCTEST.md for results (431 of 548 pass;
the rest are xterm-only features or manual-vs-xterm disagreements) and how to run it.

## Added since the first cut
DECRQCRA, ISO guarded areas (SPA/EPA), more DSR reports (keyboard, macro space, data integrity, extended CPR),
conformance-level gating, DECSCL hard reset, DECLRMM line-attribute rules.

## Windows taskbar Jump List
`crates/vt520/src/jumplist.rs` (Windows only; no-ops elsewhere) builds the "Recent profiles" category of the
taskbar Jump List with `ICustomDestinationList`, on a short-lived thread. Each entry is a shell link to
`vt520.exe --profile <id>`; `main.rs` reads that argument and `App::start_up` connects the profile on the first
frame. The recent profiles are `State::recent_profiles` in `state.json` (most recent first, at most 10, updated in
`App::connect_profile`); the list is rebuilt at start-up and after each connect. The app sets the explicit
AppUserModelID `SteveIves.VT520` at the start of `main`, and the Start menu shortcut in
`packaging/windows/vt520.wxs` carries the same one: if they differ, a pinned shortcut shows a different Jump List
from the running window. 
## Single instance
`crates/vt520/src/single_instance.rs`. `State::single_instance` (state.json, on by default, set by the checkbox "Launch all connections in a single window" in the Program options (the cog button in the tab strip); it is app-wide and read before any window exists, so it is not
in `Prefs`) decides it. At start `main` calls `forward`, which reads `instance.json` in the config folder (a loopback
TCP port and a random token), sends one JSON line `{"token", "profile"}` and waits up to 2 s for `ok`; on success the
process exits without a window. Otherwise it carries on as the first instance: `App::new` calls `listen`, which binds
a free loopback port, writes `instance.json` and serves requests on a thread, passing them over an mpsc channel and
calling `request_repaint`. `App::handle_requests` queues them while a pop-up is open (`modal_open`), then connects the
profile as `--profile` does and restores and focuses the window. A stale file (crash) just fails to connect, so the
new process takes over. Loopback TCP with a token in the user's config folder is used instead of a named pipe or Unix
socket so one implementation serves all platforms using only std. The setting takes effect on the next start.
