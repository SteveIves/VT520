//! Which control functions each operating level accepts. VT100 mode (level 1) ignores a list of
//! functions that came with the VT200 series; level 2 and above has them. Sources: VT420 Programmer
//! Reference Manual, Table 4-1 (functions ignored in level 1) and Table 5-1 (character sets);
//! VT220 Programmer Reference Manual, Table 4-3 and the SGR split; VT320 guide, Appendix E
//! ("VT300 mode only"). The VT520 manual marks some of these "level 4 or higher", but the three
//! older manuals agree that VT200 and VT300 terminals had them, so level 2 is the threshold.

use vt520_core::{Attr, Terminal};

const L1: &str = "\x1b[61\"p";
const L2_7BIT: &str = "\x1b[62;1\"p";

fn term(input: &str) -> Terminal {
    let mut t = Terminal::new();
    t.feed(input.as_bytes());
    t
}

fn reply(t: &mut Terminal) -> String {
    t.take_output().iter().map(|&b| char::from(b)).collect()
}

#[test]
fn ich_is_ignored_in_vt100_mode() {
    let t = term(&format!("{L1}abc\x1b[1;1H\x1b[2@"));
    assert_eq!(t.line_text(0), "abc");
    let t = term(&format!("{L2_7BIT}abc\x1b[1;1H\x1b[2@"));
    assert_eq!(t.line_text(0), "  abc");
}

#[test]
fn selective_erase_and_decsca_are_ignored_in_vt100_mode() {
    let t = term(&format!("{L1}abc\x1b[?2J"));
    assert_eq!(t.line_text(0), "abc", "DECSED");
    let t = term(&format!("{L1}abc\x1b[1;1H\x1b[?2K"));
    assert_eq!(t.line_text(0), "abc", "DECSEL");
    let t = term(&format!("{L1}\x1b[1\"qa"));
    assert!(!t.cell(0, 0).protected, "DECSCA");
    // The same sequences work at level 2.
    let t = term(&format!("{L2_7BIT}abc\x1b[?2J"));
    assert_eq!(t.line_text(0), "");
    let t = term(&format!("{L2_7BIT}\x1b[1\"qa"));
    assert!(t.cell(0, 0).protected);
}

#[test]
fn sgr_off_codes_need_level_2() {
    // VT220 manual / VT520 SGR table: 0, 1, 4, 5 and 7 work at level 1; 22, 24, 25 and 27 at level 2.
    let t = term(&format!("{L1}\x1b[1;4;5;7;22;24;25;27mA"));
    let a = t.cell(0, 0).attr;
    assert!(a.has(Attr::BOLD) && a.has(Attr::UNDERLINE) && a.has(Attr::BLINK) && a.has(Attr::REVERSE));
    let t = term(&format!("{L1}\x1b[1;4;5;7;0mA"));
    assert!(!t.cell(0, 0).attr.has(Attr::BOLD), "SGR 0 works at level 1");
    let t = term(&format!("{L2_7BIT}\x1b[1;4;5;7;22;24;25;27mA"));
    assert_eq!(t.cell(0, 0).attr, Attr::default());
}

#[test]
fn decstr_is_ignored_in_vt100_mode() {
    // Insert mode survives a soft reset that the terminal ignores.
    let t = term(&format!("{L1}ab\x1b[1;1H\x1b[4h\x1b[!pX"));
    assert_eq!(t.line_text(0), "Xab");
    let t = term(&format!("{L2_7BIT}ab\x1b[1;1H\x1b[4h\x1b[!pX"));
    assert_eq!(t.line_text(0), "Xb");
}

#[test]
fn decrqss_and_decrqupss_are_ignored_in_vt100_mode() {
    let mut t = term(&format!("{L1}\x1bP$qm\x1b\\\x1b[&u"));
    assert_eq!(reply(&mut t), "");
    let mut t = term(&format!("{L2_7BIT}\x1bP$qm\x1b\\"));
    assert_eq!(reply(&mut t), "\x1bP1$r0m\x1b\\");
}

#[test]
fn c1_selection_is_ignored_in_vt100_mode() {
    // S8C1T has no effect at level 1, so replies stay 7-bit.
    let mut t = term(&format!("{L1}\x1b G\x1b[5n"));
    assert_eq!(reply(&mut t), "\x1b[0n");
    let mut t = term(&format!("{L2_7BIT}\x1b G\x1b[5n"));
    assert_eq!(reply(&mut t), "\u{9b}0n");
}

#[test]
fn vt100_mode_has_only_g0_and_g1_and_no_supplemental_sets() {
    // Designating G2 and invoking it does nothing at level 1; at level 2 it draws a line.
    let t = term(&format!("{L1}\x1b*0\x1bnq"));
    assert_eq!(t.line_text(0), "q");
    let t = term(&format!("{L2_7BIT}\x1b*0\x1bnq"));
    assert_eq!(t.line_text(0), "\u{2500}");
    // DEC Special Graphics is allowed at level 1; DEC Technical is not (it keeps the old set).
    let t = term(&format!("{L1}\x1b(0\x1b(>q"));
    assert_eq!(t.line_text(0), "\u{2500}");
    let t = term(&format!("{L2_7BIT}\x1b(0\x1b(>q"));
    assert_ne!(t.line_text(0), "\u{2500}");
    // National replacement sets are allowed at level 1.
    let t = term(&format!("{L1}\x1b(Aa#"));
    assert_eq!(t.line_text(0), "a\u{a3}");
}

#[test]
fn vt100_mode_clears_the_eighth_bit_of_received_characters() {
    // VT420 manual, level 1: "The terminal sets the eighth bit of all received characters to 0."
    let mut t = term(L1);
    t.feed(&[0xC1]);
    assert_eq!(t.line_text(0), "A");
    let mut t = term(L2_7BIT);
    t.feed(&[0xC1]);
    assert_eq!(t.line_text(0), "\u{c1}");
}

#[test]
fn decscpp_needs_level_2() {
    let t = term(&format!("{L1}\x1b[132$|"));
    assert_eq!(t.cols(), 80);
    let t = term(&format!("{L2_7BIT}\x1b[132$|"));
    assert_eq!(t.cols(), 132);
}

#[test]
fn vt100_mode_never_claims_to_be_more_than_a_vt102() {
    // The factory Terminal ID is VT520, but VT100 mode answers as a VT102.
    let mut t = term(&format!("{L1}\x1b[c"));
    assert_eq!(reply(&mut t), "\x1b[?6c");
    let mut t = term(&format!("{L2_7BIT}\x1b[c"));
    assert_eq!(reply(&mut t), "\x1b[?65;1;2;7;9;12;18;19;21;23;24;42;44;45;46c");
}

#[test]
fn ignored_sequences_are_recorded_for_the_trace_only_when_asked() {
    // Queries the manual defines but the terminal does not answer: DECRQTSR, DECRQPKFM, DECRQKT.
    let input = b"\x1b[\"v\x1b[1$u\x1b[+x\x1b[5,u\x1b[1m\x1b[c\x1b[?7$p";
    let mut t = Terminal::new();
    t.feed(input);
    assert!(t.take_unhandled().is_empty(), "off by default");
    t.set_record_unhandled(true);
    t.feed(input);
    let seen: Vec<String> = t.take_unhandled().iter().map(|s| String::from_utf8_lossy(s).into_owned()).collect();
    assert_eq!(seen, ["\x1b[1$u", "\x1b[+x", "\x1b[5,u"], "answered and handled sequences are not listed");
    assert!(t.take_unhandled().is_empty(), "taking them empties the list");
}

#[test]
fn decrqde_reports_the_displayed_extent() {
    // OpenVMS asks right after login and stalls for seconds if nothing answers.
    let mut t = term("[\"v");
    assert_eq!(reply(&mut t), "[24;80;1;1;1\"w");
    let mut t = term(&format!("{L2_7BIT}[\"v"));
    assert_eq!(reply(&mut t), "[24;80;1;1;1\"w");
    assert_eq!(reply(&mut term(&format!("{L1}[\"v"))), "", "VT100 mode has no such query");
}

#[test]
fn a_hard_reset_keeps_the_size_the_window_gave_the_display() {
    // OpenVMS sends DECSCL at login; the window must not shrink to the Set-Up's 80x24.
    for reset in ["\x1b[65\"p", "\x1b[62\"p", "\x1bc"] {
        let mut t = Terminal::new();
        t.resize_window(120, 40);
        t.feed(reset.as_bytes());
        assert_eq!((t.cols(), t.rows()), (120, 40), "{reset:?}");
    }
    // Without a window-given size the Set-Up's own is still used, and a host can still change it.
    let mut t = Terminal::new();
    t.feed(b"\x1b[?3h");
    assert_eq!(t.cols(), 132);
    t.feed(b"\x1bc");
    assert_eq!((t.cols(), t.rows()), (80, 24));
}

#[test]
fn da1_lists_ansi_colour_only_when_asked() {
    let mut t = term("\x1b[c");
    assert_eq!(reply(&mut t), "\x1b[?65;1;2;7;9;12;18;19;21;23;24;42;44;45;46c");
    t.set_reports_colour(true);
    t.feed(b"\x1b[c");
    assert_eq!(reply(&mut t), "\x1b[?65;1;2;7;9;12;18;19;21;22;23;24;42;44;45;46c");
}
