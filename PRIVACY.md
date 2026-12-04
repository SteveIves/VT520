# Privacy policy

*Last updated: 4 December 2026.*

**VT520 Emulator does not collect any information about you or your use of it.** It has no accounts,
no analytics, no telemetry, no crash reporting and no automatic update check. Nothing is sent to the
author, to GitHub, or to anyone else.

**If that ever changed, we would not pass on or sell any information to any third party.** Any change that
collected information would be announced in the release notes and in this document, and would be a choice
the user makes, not something switched on for them.

## What the program connects to

VT520 makes network connections only to the hosts you set up in a profile (SSH, Telnet), and talks to the
serial ports, local shells and WSL distributions you choose. What you type and what the host sends goes
between your computer and that host, and nowhere else. The program has no server of its own. Those hosts
have their own privacy practices, which this policy does not cover.

The About view and the user guide have links (documentation, "Report a problem", "Request a feature", the
GitHub repository). They open in your web browser only when you click one, and nothing is sent until you
do. The links to report a problem or request a feature open a blank GitHub issue form in your browser; what
you put in an issue is up to you, and is then governed by GitHub's policies.

## What is stored on your computer

Everything the program remembers stays on your computer, in the folder `%APPDATA%\SteveIves\vt520` on
Windows and `~/.config/SteveIves/vt520` on Linux and macOS:

- your profiles, Set-Up values, Preferences, window position and size, light or dark choice, and the
  profiles you used most recently (`profiles.json`, `default-settings.json`, `default-preferences.json`,
  `state.json`);
- on Windows, the recently used profiles are also given to the taskbar's Jump List, which Windows keeps;
- text sent to the VT520's printer, in `print.txt`, and, only if you turn on the trace option in
  Preferences, a log of everything sent and received (`trace.log`). A trace can contain what you typed,
  including passwords, so it is off by default and you should delete it when you have finished with it;
- SSH host keys, which are added to the `known_hosts` file in your `.ssh` folder, as OpenSSH does. The
  program also reads your OpenSSH `config` file and the private keys you point it to, to make connections
  you asked for.

An SSH password is remembered **only if you choose to** (the question after a login). It is kept in the
system's credential store (Windows Credential Manager, the macOS Keychain, or the Secret Service on Linux),
never in the program's files. Deleting the profile deletes its remembered password, and you can also remove it
in the credential store yourself.

None of this is read by anything else. To remove it, uninstall the program and delete the folder above
(uninstalling leaves it behind so that a later install finds your settings).

## Changes to this policy

Changes are made in this file and can be seen in the repository's history at
<https://github.com/SteveIves/VT520/commits/master/PRIVACY.md>.

## Questions

Open an issue at <https://github.com/SteveIves/VT520/issues>.
