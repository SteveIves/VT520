# Conformance testing with esctest

Result at the time of writing: **432 passed, 116 failed** (548 tests). The failures are classified
below. None of the 116 is currently believed to be a VT520 behaviour that the core gets wrong, but
"believed" rests on the manual, not on hardware; see the last section.

## How to run

```
git clone https://gitlab.freedesktop.org/terminal-wg/esctest.git     # or the GitHub mirror
tools/esctest/run.sh <clone>/esctest <work dir>
```

`run.sh` builds `vt520-testhost` (the core behind stdin/stdout pipes), converts a private copy of
esctest to Python 3 (`prepare.py`), runs it with `--expected-terminal=vt520` and writes
`failures.txt`. esctest is GPL-2.0: the converted copy is for local testing and must not be committed.
lib2to3 is not in Python 3.13+, so the conversion uses `python3` inside WSL if needed.

`vt520-testhost` also answers the xterm window-size queries esctest uses to learn the screen size
(`CSI 18 t`). Those are not VT520 functions, so they never reach the core.

## In CI

The `esctest` job in `.github/workflows/ci.yml` runs this on Ubuntu (Python 3.12, because `prepare.py` needs
`lib2to3`) against a pinned esctest commit, then runs `tools/esctest/compare.py`. The job fails when a test
fails that is not listed in `tools/esctest/baseline.txt`. Each line there carries a category that says why the
failure is expected and how well that was checked. When a listed test starts to pass, the job says so; remove
its line so that a later regression in it is caught. To change the pinned commit, change `ESCTEST_COMMIT`
and review the diff in failures.

## What `prepare.py` changes, and why

- Pipes instead of a tty; Python 3 fixes (float division, log encoding).
- A `vt520` expected terminal: no per-terminal known-bug expectations, xterm-style screen reading.
- DECRQCRA is sent with page 1 instead of 0. The manual says Pp=0 means "checksum all pages and
  ignore the rectangle"; xterm treats 0 as the current page. The core follows the manual.
- Expected DA1 and DA2 replies are the manual's, not xterm's.

## Remaining failures

**Not VT520 functions (xterm extensions), about 100:** colour changes and resets (about 49), window
operations (24), alternate screen buffers and title-stack/title modes (about 20), `CSI s`/`CSI u`
cursor save (7), reverse wraparound (mode 45; 7), xterm save/restore (mode 1048 and `XTSAVE`),
mode 40/41 (80/132 allow, "more fix"), selection data (OSC 52), DECELR locator reports (the manual has no locator).

**Manual and esctest disagree; the core follows the manual:**

| Test | Manual says | esctest/xterm expects |
|---|---|---|
| DECSTR_DECAWM, DECSET_DECLRMM_ModeNotResetByDECSTR | DECSTR leaves autowrap off (Table 5-6) | autowrap on after reset (xterm quirk; esctest turns it on in its own reset) |
| DECID_Basic, DECID_8bit | DECID is ignored at VT level 4 and above | a reply |
| DECDSR_DECMSR | The VT520 has 6 KB of macro space; DECMSR reports free space in 16-byte units (384 when empty) | 0 (esctest assumes no macro support) |
| DECDSR_DSRMultipleSessionStatus | reply format not given | a reply |
| DECSCL_RISOnChange | DECSCL does a hard reset (core does); the test then uses DECRQCRA at level 1, but DECRQCRA is level 4+ so a real VT520 would not answer | answer |

**Known gap, not a disagreement:** `DECRQM_DEC_DECKPM` fails because DECKPM (key position mode,
`CSI ? 81 h/l`) is a real VT520 mode that is not implemented. The core ignores the sequence and DECRQM
reports 0 (not recognised), which is honest while the keyboard still sends character codes. The manual
also leaves `?81` out of the DECRQM tables (5-3 and 5-5) although SM/RM accept it, so it does not say what
DECRQM should report. Implementing it means extended keyboard reports (DECEKBD) and DECSMKR in the keyboard
crate; see `docs/KEYBOARD.md`.

## Decisions where the manual is silent or ambiguous

Each is recorded in code with a source comment and in `crates/vt520-core/tests/manual_rules.rs`.

- **ICH/DCH** depend only on the left/right margins, not top/bottom (the manual says "scrolling margins").
- **IND/RI/NEL/LF/FF/VT** at the bottom/top margin scroll only when the cursor is inside the left/right margins.
- **CBT** ignores margins and stops at column 1 (manual).
- **ED 2** erases everything, including ISO guarded cells (manual: "the complete display").
- **SPA/EPA** (ESC V / ESC W) are in the manual only as names in the C1 table. Guarded cells are skipped by
  ED 0/1, EL and ECH, and are ignored by DECSED/DECSEL, following esctest.
- **DECRQCRA checksum**: the manual defines the report format but not the algorithm. The core uses the
  negated 16-bit sum of cell codes, which is the convention esctest assumes.
- **DA2** reports a PC keyboard (`CSI > 64 ; 20 ; 1 c`), since this emulator is driven from a PC keyboard.

## The limit of this evidence

esctest is an independent check on the control-function behaviour, but its expectations are xterm's.
Where the manual and esctest agree, confidence is good. Where only one speaks, the other is silent.
Neither is a real VT520. Closing that gap needs captures or tests from a real terminal.
