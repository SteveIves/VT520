# The user guide site

The end-user documentation is one static page, `site/index.html`, published by GitHub Pages at
<https://steveives.github.io/VT520/> (the app's About view links to it). There is no build step: the page is
hand-written HTML and CSS (light and dark by the reader's system setting), with its pictures in `site/images/`.

## Publishing

`.github/workflows/pages.yml` uploads `site/` and deploys it. It runs when a change to `site/` reaches `master`,
and can be run by hand from the Actions tab.

**One-time setup:** in the repository's **Settings, Pages, Build and deployment**, set **Source** to **GitHub
Actions** (or run `gh api -X POST repos/SteveIves/VT520/pages -f build_type=workflow`). Until that is done the
workflow's deploy step fails.

The privacy policy, the license and the keyboard notes are not second copies: `.github/scripts/make-site-pages.py`
makes `site/privacy.html` from `PRIVACY.md`, `site/license.html` from `LICENSE.md` and `site/keyboard.html` from
`docs/KEYBOARD.md` (with the guide's style sheet) in the workflow, and the generated files are not kept in git. Edit the Markdown file, never the generated page. To make
them locally: `pip install markdown`, then `python .github/scripts/make-site-pages.py`.

To look at the page locally, open `site/index.html` in a browser.

## Keeping it right

The page describes what the app does today, so a change to the user interface (a new Preferences option, a
renamed button, a new connection type, a new key) should change `site/index.html` in the same pull request. The
other places that describe the same things are the README and `docs/KEYBOARD.md`.

## The pictures

All are screenshots of the window, 832 pixels wide, with the app's built-in dark theme unless the name says otherwise. The Set-Up picture is wider, so that the menu tabs fit on one row, and the pictures of pop-ups are taken in a taller window so that the whole pop-up shows. They show made-up profiles with `example.com`
host names and a small local Telnet server sending the demo screen, so nothing on a real machine appears in them.
Replace one by saving a new picture over the file; the page refers to them by name.

| File | Shows |
|---|---|
| `terminal.png`, `terminal-amber.png`, `terminal-light.png` | A connected tab (white, amber, and light mode) |
| `profiles-dark.png`, `profiles-light.png` | The Profiles list |
| `new-profile.png` | The New profile dialog |
| `new-connection.png` | The list the **+** button opens |
| `profile-ssh.png`, `profile-serial.png`, `profile-local.png` | The top of the Edit pop-up (what the profile connects to) for a profile of each type |
| `setup.png` | The Set-Up pop-up (the defaults for new profiles) |
| `preferences.png` | The Preferences, in the Edit pop-up (the defaults for new profiles) |
| `about.png` | The About view |
| `icon.png` | The application icon, used in the page header and as its favicon |

Not pictured yet: the SSH prompts (host key, password), the profile's own Set-Up with each menu open, and a WSL
profile.
