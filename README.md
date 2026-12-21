# VT520 Emulator

A software emulation of the DEC VT520 terminal, written in Rust: a tabbed desktop application for Windows, macOS and
Linux that behaves like a VT520 in VT mode, driven from a PC keyboard, and connects to modern hosts as well as old ones.

- **Connections in tabs:** SSH (built in), Telnet, serial ports, local shells and, on Windows, WSL.
- **Saved profiles,** each with its own connection details, VT520 Set-Up and preferences. Import them from PuTTY, or
  export them to another computer.
- **VT520 behaviour:** VT100 to VT500 conformance levels, pages, the status line, user-defined keys, soft and national
  character sets and rectangular editing, plus UTF-8 and ANSI colour for current hosts.
- **Console mode** (Windows): run a session inside Windows Terminal.

The **[user guide](https://steveives.github.io/VT520/)** covers installing, profiles and connecting in full.

## Installing

Download the package for your system from the [latest release](https://github.com/SteveIves/VT520/releases/latest).

| System | Package | Install |
|---|---|---|
| Windows (x64 or ARM64) | `.msi` | Double-click it. |
| macOS 11 or later (Apple silicon or Intel) | `.dmg` | Open it and drag **VT520** onto **Applications**. See [Unsigned packages](#unsigned-packages) for the first launch. |
| Debian, Ubuntu (x86_64 or arm64) | `.deb` | `sudo apt install ./vt520-<version>-linux-<arch>.deb` |
| Fedora, RHEL, Rocky Linux, openSUSE (x86_64 or arm64) | `.rpm` | `sudo dnf install ./vt520-<version>-linux-<arch>.rpm` |

On Linux, `uname -m` tells you which to take: `x86_64` is `x86_64`, and `aarch64` is `arm64`. Each release has a
`SHA256SUMS` file to check the downloads against.

### Linux package repository

Installing the `.deb` or `.rpm` also sets up VT520's signed package repository, so later versions arrive with your
system's other updates. (openSUSE does not get the repository: install the newer file to update.)

On Fedora, RHEL, Rocky Linux, AlmaLinux, Debian and Ubuntu you can instead add the repository first:

```
curl -fsSL https://linux-packages.steveives.com/add-repo.sh | sudo sh
```

Then install with `sudo dnf install vt520`, or `sudo apt update && sudo apt install vt520`.

## Updating

VT520 checks about once a day for a newer release and shows a button in the tab strip when there is one. On Windows it
can download, check and install it; on macOS and Linux it downloads the package or shows the command that updates it.
You can switch this off with **Check for updates** in the Program options. See
[Updating](https://steveives.github.io/VT520/#updating) in the user guide.

## Platform status

Windows is the main platform; macOS and Linux are new. The macOS version has been tried on one Apple silicon Mac
(typing, saved passwords, local shells and SSH), but serial lines have not been tried there. The Linux packages are
installed and started in clean Ubuntu and Rocky Linux containers when they are built, but have not been widely tried on
a desktop. Expect some rough edges, and please report them.

## Unsigned packages

Code-signing certificates cost money, which this project does not have, so your system may warn you. This is expected.

- **Windows:** at **"Windows protected your PC"**, choose **More info**, then **Run anyway**. The administrator prompt
  says the publisher is **Unknown**.
- **macOS:** try to open VT520 once, choose **Done**, then go to **System Settings**, **Privacy & Security** and choose
  **Open Anyway**. You only need to do this once.
- **Linux:** the repository and the RPMs are signed. A downloaded `.deb` has no signature of its own, so your software
  centre may call it third party.

## Problems and suggestions

Please [open an issue](https://github.com/SteveIves/VT520/issues/new/choose) to report a problem or request a feature.

The program collects no information about you; see the [privacy policy](PRIVACY.md).

## License

BSD 2-Clause; see [LICENSE.md](LICENSE.md).
