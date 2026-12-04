# Releasing

Releases are made by the **Release** workflow (`.github/workflows/release.yml`). Nothing is typed by
hand: not the version, and not the tag.

## Making a release

Open the repository's **Actions** tab, choose **Release**, and press **Run workflow** on `master`
(or run `gh workflow run release.yml --ref master`). The workflow:

1. Works out the version: the major and minor numbers from the workspace `Cargo.toml`, and this
   run's number (GitHub's `run_number`, which only ever goes up) as the build number, for example
   `0.9.57`. Change major and minor in `Cargo.toml` when you want a new one; the build number carries
   on counting. (Like the local `build-number.txt` it can skip numbers: dry runs and failed runs use
   some.)
2. Runs the same tests as CI (`ci.yml`), including esctest.
3. Builds and **tests** each package: the program is built with that version (`vt520 --version` must
   say so), the package is made, then it is installed on a clean system and started. Windows packages are
   installed and uninstalled with `msiexec`; the DEB is installed in an Ubuntu container and the RPM in a
   Rocky Linux container.
4. Only if all of that passed, creates the release **`v0.9.57`** (the tag is made here, on the commit that
   was built) as a **pre-release**, with the packages, `SHA256SUMS`, and release notes: the header in
   `packaging/release-notes-header.md` (what to expect from unsigned packages) followed by GitHub's
   generated list of changes.

### Choosing the platforms

The **platforms** input is `all` (the default, and what a run that does not say gets), `windows` or
`linux` (`gh workflow run release.yml -f platforms=windows`). Only that platform's packages are built and tested.
The unit tests (`ci.yml`) run only on that platform's system, and the esctest conformance run, which checks the
terminal core, always runs. A release made for one platform has only that platform's packages and
`SHA256SUMS` covers just those; it is still a normal pre-release with its own tag. Combine it with **dry_run**
to try one platform's packaging without publishing.

### Dry run

Tick **dry_run** (`gh workflow run release.yml -f dry_run=true`) to do steps 1 to 3 and stop: the packages
are attached to the workflow run as downloadable artifacts, and no tag or release is made. A run from
any branch other than `master` is always a dry run, so changes to the packaging can be tried on a branch.
Do this after changing anything in `packaging/` or the workflow.

## The packages

| Platform | File | Built by |
|---|---|---|
| Windows x64, ARM64 | `vt520-<version>-windows-x64.msi`, `-windows-arm64.msi` | WiX Toolset v5, `packaging/windows/vt520.wxs` |
| Debian, Ubuntu (x86_64, ARM64) | `vt520-<version>-linux-amd64.deb`, `-linux-arm64.deb` | `cargo deb` |
| Fedora, RHEL, openSUSE (x86_64, aarch64) | `vt520-<version>-linux-x86_64.rpm`, `-linux-aarch64.rpm` | `cargo generate-rpm` |

Each architecture is built on a runner of that architecture. The Linux program is built inside a
`rockylinux:9` container (the `linux-build` job) so that it runs on Red Hat Enterprise Linux 9 and its
clones: a program needs the glibc it was built with, and Rocky 9 has the oldest (2.34) of the supported
distributions; Ubuntu 22.04 (2.35) and anything newer run it too. The `linux` job then makes the DEB and the
RPM from that program on an Ubuntu 22.04 runner (`cargo deb` needs Debian's `dpkg-shlibdeps`, and the install
tests need Docker, which a container job does not have). Do not build the program on a newer image than
Rocky 9, or the RPM will no longer install there.

- **Windows.** A per-machine install in `Program Files\VT520` with a Start menu shortcut, and a licence page.
  Installing a newer MSI replaces an older install (`UpgradeCode` in `vt520.wxs` must never change).
  Uninstalling leaves the user's settings in `%APPDATA%\SteveIves\vt520`. The installer's text is the
  repository's `LICENSE.md` (`make-license-rtf.ps1` converts it).
- **Linux.** The program in `/usr/bin`, a desktop entry and the icon. The packaging details are in
  `crates/vt520/Cargo.toml` (`[package.metadata.deb]` and `[package.metadata.generate-rpm]`); the version
  is given on the command line. The window library loads some libraries only when it runs, so they
  are listed by hand as dependencies; add to the lists if a clean install turns out to need more.
- **macOS (switched off).** `VT520.app` with the universal (arm64 and x86_64) executable, in a disk image with an
  `/Applications` shortcut. The icon is made from `assets/icon.png`, which is only 256 pixels, so the
  larger icon sizes are left out. See "macOS is switched off" below.

## macOS is switched off

macOS is **not currently supported, and is planned for the future**: there is no macOS build, test or package in
any workflow. The build had only ever been run on a GitHub
build server, never on a Mac that a person sat at, so things such as the keyboard handling (`keytap.rs`)
and the Keychain were unverified, and the hosted macOS runners were often unavailable (a job could wait
for a runner for a quarter of an hour and be cancelled). It stays off until there is a Mac to test on.

To bring it back, in `.github/workflows/`: uncomment the `macos` job in `release.yml`; add `macos` to its
`platforms` options, to the `check` job (the output, the accepted values and the loop) and to the `publish`
job's `needs` and condition; restore the macOS line in the `plan` job of `ci.yml`. Then restore the `.dmg`
row in `packaging/release-notes-header.md`, the README's install table and the user guide's Download and
Install sections (they are in git history). `packaging/macos/make-dmg.sh` and the macOS code in the app are
untouched.

## Not signed

None of the packages are signed, because that needs certificates that cost money, so users see warnings
that the README's [Installing](../README.md#installing) section explains, and each release's notes say so
at the top.

- **Windows** SmartScreen and "Unknown publisher" go away with a code-signing certificate (for example
  Azure Trusted Signing); add a `signtool` step before the MSI is uploaded, with the certificate in a
  repository secret, and skip it when the secret is absent so that unsigned builds keep working.
  SmartScreen reputation for a new certificate can still take a while to build.
- **macOS** would need an Apple Developer ID to sign and notarize (`codesign`, `notarytool`, `stapler`). The
  disk image was only ad-hoc signed (`codesign -s -`), which Apple silicon needs to run it at all.
- **Linux** packages are not GPG-signed and are not in an apt or yum repository, so they are installed from the
  downloaded file.
