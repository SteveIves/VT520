# AGENTS.md

## UI conventions

These apply to every pop-up dialog in `vt520`. Open every pop-up with `dialog::modal` in
`crates/vt520/src/dialog.rs`, and use its `buttons`, `default_button`, `enter_pressed` and
`escape_pressed` rather than laying out button rows or reading keys by hand.

- Pop-ups are **modal**: the rest of the window is blocked while one is open, and **keyboard input
  goes to the pop-up**, never to the terminal behind it. Any new pop-up must be counted in
  `App::modal_open`.
- **Enter presses the default (affirmative) button**, drawn highlighted with `dialog::default_button`;
  **Escape presses Cancel** (or No).
- A question is answered with **Yes and No**, not Cancel and the action name.

- The button row is **right-justified**.
- The **affirmative (primary) button is rightmost**. Cancel is to its left, and any other choice
  (such as "Don't save") goes between them: on screen, `Cancel  Don't save  Save`.
- A pop-up whose job is to lead on to another pop-up (the Edit profile pop-up, which opens Set-Up) puts that
  button at the **left** of the same row as its right-justified Close.
- `dialog::modal` gives the dialog a definite width so the right-justified row has an edge to align to;
  use `dialog::modal_of_width` for one with a lot in it (Set-Up and the Edit profile pop-up are pop-ups of this kind).

## Buttons

- **Every button on a page, or in the body of a pop-up, is drawn blue**: use `dialog::default_button`, or
  `dialog::button_enabled` where it can be greyed out. (The row of buttons at the foot of a pop-up is the
  exception; see the pop-up rules above: only its affirmative button is highlighted, and Cancel, No and
  other choices stay plain.)
- Small controls that are not really actions, such as the `+` in the tab strip, items of a menu and the
  close button of a tab, are not buttons in this sense and keep their normal look.

## Versioning

The app's version is `major.minor.build`. Change major and minor by hand in the workspace
`Cargo.toml` (`version = "0.9.0"`; its third number is unused). On a developer machine the build number is
counted by `crates/vt520/build.rs` in the untracked `build-number.txt` and goes up whenever code changes and
is built. The release workflow sets the `VT520_BUILD` environment variable to GitHub's run number instead,
which `build.rs` then uses as it is; releases and their tags are made by that workflow, never by hand (see
`docs/RELEASING.md`). `vt520::VERSION` holds the full string.

## File formats

- **Use JSON, not TOML**, for any file the user or the app reads and writes (settings, preferences,
  profiles, and any new ones). The user dislikes TOML.
- Use `serde_json`. The existing embedded data catalogue (`crates/vt520-setup/data/setup.toml`) is
  source data compiled into the program, not a user file, and has not been converted.

## User documentation

The user guide is the single page `site/index.html`, published to GitHub Pages by
`.github/workflows/pages.yml` (see `docs/SITE.md`). When you change something a user can see or do (a
Preferences option, a button's name, a connection type, a key), update the page in the same change.
