# Set-Up catalogue status

`crates/vt520-setup/data/setup.toml` holds every Set-Up feature from EK-VT520-RM Table 2-10
(pp. 2-61..2-65): menu, label, kind, factory default, host control mnemonics, scope.
The table was read from rendered page images because text extraction scrambles its columns.

## Done
- 138 features, with factory defaults and host mnemonics.
- `scope` separates VT520 features (in scope) from ASCII emulation (deferred) and VT525 colour (out of scope).

## Source of truth
`setup.toml` is now the source of truth (the generator script that first produced it is gone).
`vt520_setup::settings` holds the values (`Settings`, `SetupStore` with factory/saved/current copies),
validates them against the catalogue, saves and loads them as TOML, and converts them to the core's
`TerminalConfig` (`Settings::terminal_config`).

## Enum choices
All in-scope enums have choices. The port-select entries are dialogs (per-session port assignment), not enums.
Lines per screen is 26/42/53 (DECSNLS); its default is taken as 26 (Table 2-10 says "24, 25 or 26").

## To do
- Record context-sensitivity rules (Table 2-2) as data: which features dim when another is set.
- Record which settings Save settings does NOT persist (section 2.3.2).
- Record per-feature effects of Lock user preferences.
- Cross-check each default against the Installation and Operating manual's Set-Up screens.
- Most features only reach the core through `TerminalConfig`; the rest (comm, modem, printer port, sounds, saver
  timers) are stored but have no effect until the app uses them.

## Manual inconsistencies found (also recorded as `note` in the catalogue)
- Print extent default: Table 2-10 says full page; DECPEX text says scrolling region.
- Print port default: Table 2-10 says Print=comm3; section 2.13.1 says Print=none for all sessions.
- Lines per page: Figure 2-7 lists 24/25/36/42/48/50/72; DECSLPP lists 24,25,36,41,42,48,52,53,72; Table 2-4 adds 43.
- Host mnemonics differ between Table 2-7/2-8 and Table 2-10 for some keyboard features (DECKCV vs DECSKCV, DECLCK vs DECSLCK, DECWBV vs DECSWBV, DECMBV vs DECSMBV, DECKPM vs DECPCTERM).
- Figure labels differ from Table 2-10 ("Save lines off top" vs "Review previous lines", "Zero font" vs "Zero").
- Zero default: Table 2-10 shows "0"; DECSZS says 1 = oval.
Resolving these needs real-hardware behaviour or other sources; the manual alone cannot settle them.
