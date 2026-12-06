# VT520 Emulator

A software emulation of the DEC VT520 terminal, written in Rust: a tabbed desktop application that
behaves like a VT520 in VT mode, driven from a PC keyboard, and connects to modern hosts as well as old ones.

**This application is a work in progress.** It has not reached 1.0 yet. Feel free to give it a try, and
[report any problem you find](https://github.com/SteveIves/VT520/issues).

## Documentation

The user guide, with how to download, install, configure profiles and connect, is at
**<https://steveives.github.io/VT520/>**.

The program collects no information about you; see the [privacy policy](PRIVACY.md).

## Installing

Download the package for your system from the [Releases](https://github.com/SteveIves/VT520/releases) page.
Each release has a `SHA256SUMS` file to check the downloads against.

| System | Package | Install |
|---|---|---|
| Windows (x64 or ARM64) | `.msi` | Double-click it. |

Once installed, VT520 checks about once a day for a newer release and shows a button in the tab strip when there is one;
the button offers to download it, check it against `SHA256SUMS` and install it. Switch this off with **Check for updates** in the
Program options.

**Only Windows is supported for now.** Linux and macOS are planned for the future.

### These packages are not signed

Signing needs certificates that cost money, which this project does not have, so the packages are
**not signed** and Windows will warn you about that. This is expected, and not a sign that anything is wrong with the
download (the checksums are there to check that). SmartScreen says **"Windows protected your PC"**: choose
**More info**, then **Run anyway**. The installer's administrator prompt says the publisher is **Unknown**.

## License

BSD 2-Clause; see [LICENSE.md](LICENSE.md).
