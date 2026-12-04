# VT520 Emulator

[![CI](https://github.com/SteveIves/VT520/actions/workflows/ci.yml/badge.svg)](https://github.com/SteveIves/VT520/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/rust-2024_edition-orange?logo=rust)](https://www.rust-lang.org/)
[![Release](https://img.shields.io/github/v/release/SteveIves/VT520?include_prereleases)](https://github.com/SteveIves/VT520/releases)
[![License](https://img.shields.io/badge/license-BSD_2--Clause-blue)](LICENSE.md)
[![Platforms](https://img.shields.io/badge/CI_tested_on-Windows_%7C_Linux-lightgrey)](https://github.com/SteveIves/VT520/actions/workflows/ci.yml)

**THIS APPLICATION IS A WORK IN PROGRESS.** It has not reached what I consider to be a releasable
1.0 state yet. Basic functionality is working, but a lot more testing is needed before it should
be used in production scenarios. Feel free to give it a try, and report any problems that you find
as an issue in this repository.

---

A software emulation of the DEC VT520 terminal, written in Rust. It is a tabbed desktop application
that behaves like a VT520 in VT mode (the ASCII emulations and the VT525 colour features are not
included), driven from a PC keyboard, and it connects to modern hosts as well as old ones. Windows
is the first target.

## Documentation

The user guide, with how to download, install, configure profiles and connect, is at
**<https://steveives.github.io/VT520/>** (its source is in `site/`; see [docs/SITE.md](docs/SITE.md)).

The program collects no information about you; see the [privacy policy](PRIVACY.md).

## Installing

Download the package for your system from the
[Releases](https://github.com/SteveIves/VT520/releases) page. Releases are made by the project's
[Release workflow](docs/RELEASING.md); each has a `SHA256SUMS` file to check the downloads against.

| System | Package | Install |
|---|---|---|
| Windows (x64 or ARM64) | `.msi` | Double-click it. |
| Debian, Ubuntu (amd64 or arm64) | `.deb` | `sudo apt install ./vt520-<version>-linux-amd64.deb` |
| Fedora, RHEL, openSUSE (x86_64 or aarch64) | `.rpm` | `sudo dnf install ./vt520-<version>-linux-x86_64.rpm` |
| macOS (Apple silicon or Intel) | `.dmg` | Open it and drag VT520 to Applications. |

### These packages are not signed

Signing needs certificates that cost money, which this project does not have, so the packages are
**not signed** and your system will warn you about that. This is expected, and not a sign that anything is
wrong with the download (the checksums are there to check that). What you will see:

- **Windows.** SmartScreen says **"Windows protected your PC"**: choose **More info**, then **Run anyway**.
  The installer's administrator prompt says the publisher is **Unknown**.
- **macOS (best-effort).** macOS support is best-effort: the app is built and started on a build server, but has
  not been tried on a real Mac, so expect rough edges and please
  [report them](https://github.com/SteveIves/VT520/issues). The app is neither signed nor notarized, so
  macOS says it **"cannot be opened because the developer cannot be verified"** (or that it is
  "damaged"). Try to open it once, then go to **System Settings, Privacy & Security** and choose
  **Open Anyway** next to the message about VT520 (on older macOS, right-click the app and choose
  **Open**). Or, in Terminal: `xattr -dr com.apple.quarantine /Applications/VT520.app`.
- **Linux.** The packages are not GPG-signed and are not in an apt or yum repository, so install the file you
  downloaded as shown above. Your package manager may mention that the package is not from a repository.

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
  - **A local shell**, any program run on a pseudo-terminal, with command line arguments (see
    [Local shells and fancy prompts](#local-shells-and-fancy-prompts)).
  - **WSL** (Windows only): a distribution of the Windows Subsystem for Linux, started with `wsl.exe`
    (see [WSL](#wsl)). Unlike SSH to a distribution, this starts it if it is not running.
- **Profiles.** The Profiles tab lists named, saved profiles, each with its own details (host, port
  and user for SSH and Telnet; port, speed, word size, parity and stop bits for a serial line; the
  program, arguments and start folder for a local shell), its own Set-Up and its own Preferences. Add, rename, copy and delete them
  there. The **+** button opens a list of profiles to start a connection from in a new tab. New profiles
  start as a copy of the defaults, which have their own Set-Up and Preferences pages on the Profiles tab.
- **VT520 Set-Up.** The Set-Up pages (display, general, communications, keyboard, and so on) are
  reproduced for each profile. Changes apply to its open tabs and are saved at once, and the factory
  defaults can be restored. The Set-Up key opens the page for the profile of the current tab.
- **Preferences**, also per profile: how the terminal follows window resizing (scale the font, or
  change rows and columns as PuTTY does), screen colour, a custom TrueType or BDF font, UTF-8 decoding,
  closing tabs when the host disconnects, and logging of host traffic.
- **Light and dark mode.** A small sun/moon button to the right of the Profiles tab switches the
  whole window between the two. In light mode the terminal screens turn from light text on black to
  dark text on a pale screen of the profile's colour. The choice is remembered; until you make one the
  app follows the system setting.
- **About.** The (i) button at the right end of the tab strip shows the version, a short description,
  links to the documentation, to report a problem or request a feature (each opens a new issue with the right label and type) and to the repository, the copyright, and the licence text. Close (or Enter or
  Escape) dismisses it; until then the rest of the window is disabled.
- **Everyday conveniences.** Selecting text copies it to the clipboard and right-click pastes.
  When a host drops a connection the tab offers Enter to reconnect or Escape to close it.

Not included: scrollback, colour, and the ASCII-terminal emulations.

## Local shells and fancy prompts

A local profile has a **Program** (empty means your default shell: `%COMSPEC%`, usually `cmd.exe`, on
Windows, `$SHELL` elsewhere) and **Arguments**, which are passed to it when it starts. Quotes keep spaces
inside one argument (`-Command "Write-Host hi there"`), and backslashes are ordinary characters, so
Windows paths are written as they are. A full program path can have spaces in it, such as
`C:\Program Files\Cygwin\bin\bash.exe`: no quotes are needed, and if the path is followed by more words
they are taken as arguments. (If the whole text is not a file that exists, it is split into words instead,
the first being the program, so `pwsh -NoLogo` also works.)

**Start in** is the folder the program starts in. It is set as the program's working directory, which
`cmd.exe`, PowerShell and every other program honour in the same way, so there is nothing shell-specific
to add to Arguments. `~` means your home folder (`~/src` works), and quotes around the path are dropped.
Empty means wherever this app was started. A folder that does not exist is reported when you connect.

Prompt tools such as Oh My Posh, Starship and Clink assume a modern terminal: they draw Nerd Font icons
and Powerline shapes whose width the terminal and Windows can disagree about, and they redraw the input
line using cursor positions based on their own idea of those widths. In a VT520 emulator the result can
be a misplaced prompt or extra blank space. The simple fix is to start the shell without them, which
gives the shell's own default prompt:

| Shell | Arguments | What it skips |
|-------|-----------|---------------|
| PowerShell (`pwsh`, `powershell`) | `-NoProfile` | your profile script, which is where Oh My Posh and the like are started. `-NoLogo` also hides the start-up banner. |
| `cmd.exe` | `/D` | the AutoRun commands, which is how Clink (and so Oh My Posh in `cmd`) gets loaded. |

For example, a profile with Program `pwsh`, Arguments `-NoLogo -NoProfile` and Start in `~/src` opens a
plain `PS C:\Users\you\src>` prompt. Use a profile with no arguments where you want your usual prompt, and set a
TrueType Nerd Font in Preferences if you want its icons to display.

On Windows, the first time the app runs it creates two such profiles, **Command Prompt** (`cmd.exe /D`) and
**PowerShell** (`pwsh.exe -NoProfile`, or `powershell.exe -NoProfile` if PowerShell 7 is not installed).
Elsewhere (Linux and macOS) it creates one **Bash** profile, with no arguments and no start folder.
They are ordinary profiles, so edit or delete them as you like. On Windows, when the app finds WSL with at
least one distribution installed, it also adds a **WSL** profile that uses the default distribution; it does
that once, so deleting it keeps it deleted.

## WSL

A WSL profile starts a distribution directly with `wsl.exe`, so it does not need an SSH server in the
distribution, and it starts the distribution if it is not already running. The details are all optional:

| Field | Passed as | Empty means |
|-------|-----------|-------------|
| Distribution | `--distribution` | the default distribution (it is marked "(default)" in the list and pre-selected) |
| User | `--user` | the distribution's default user |
| Start in | `--cd` | the Linux home folder (`~`) |

Distribution is picked from a list read from `wsl.exe --list`; the default one is marked "(default)"
and is selected until you choose another. Choosing the default one leaves the field empty, so the
profile keeps following WSL's default. **Refresh** reads the list again, for distributions installed since. A name that is not in the list is kept as it is, in case it is installed
later. **Start in** takes `~` (the Linux home folder), a Linux path starting with `/`, or a Windows path.

The WSL type is always listed when making a new profile, but it is greyed out (with the reason as a hover
tip) away from Windows and on a Windows that does not have WSL, which is found out when the app starts.
Install it with `wsl --install`.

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
