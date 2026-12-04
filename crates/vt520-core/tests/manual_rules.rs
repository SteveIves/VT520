//! Behaviours taken from specific statements in EK-VT520-RM, or from esctest where the
//! manual is silent. Each test names its source.

use vt520_core::Terminal;

fn term(input: &str) -> Terminal {
    let mut t = Terminal::new();
    t.feed(input.as_bytes());
    t
}

fn reply(t: &mut Terminal) -> String {
    String::from_utf8(t.take_output()).unwrap()
}

#[test]
fn decscl_performs_a_hard_reset_but_leaves_the_screen() {
    // Manual, DECSCL: "When you change the operating level, the terminal performs a hard reset."
    // Everything is reset (saved cursor, insert mode) except the screen text and the cursor position, which stay so
    // that what OpenVMS printed before choosing its level is not wiped; see the DECSCL handler in the core.
    let mut t = term("x\x1b[5;6H\x1b7\x1b[4h\x1b[61\"p");
    assert_eq!(t.line_text(0), "x");
    assert_eq!(t.cursor(), (4, 5));
    t.feed(b"\x1b8");
    assert_eq!(t.cursor(), (0, 0));
    t.feed(b"y");
    assert_eq!(t.line_text(0), "y", "insert mode is off again");
}

#[test]
fn decsc_saves_the_autowrap_setting() {
    // Manual, DECSC: saved items include the "wrap flag (autowrap or no autowrap)".
    let mut t = term("\x1b[?7h\x1b7\x1b[?7l\x1b8");
    t.feed(b"\x1b[?7$p");
    assert_eq!(reply(&mut t), "\x1b[?7;1$y");
}

#[test]
fn ind_does_not_scroll_outside_left_right_margins() {
    // esctest IND_MovesDoesNotScrollOutsideLeftRight; manual silent.
    let mut t = term("\x1b[2;5r\x1b[?69h\x1b[2;5s\x1b[5;3Hx\x1b[5;6H\x1bD");
    assert_eq!(t.cursor(), (4, 5));
    assert_eq!(t.cell(4, 2).ch, 'x');
    t.feed(b"\x1b[5;3H\x1bD");
    assert_eq!(t.cell(3, 2).ch, 'x');
}

#[test]
fn cbt_ignores_margins_and_stops_at_column_one() {
    // Manual, CBT: "If an attempt is made to move past the first character position on the
    // line, then the active position stays at column one."
    let t = term("\x1b[?69h\x1b[5;30s\x1b[9;7H\x1b[2Z");
    assert_eq!(t.cursor().1, 0);
}

#[test]
fn declrmm_sets_all_lines_single_width_and_blocks_line_attributes() {
    // Manual, DECLRMM.
    let mut t = term("\x1b#6");
    assert_eq!(t.line_attr(0), vt520_core::LineAttr::DoubleWidth);
    t.feed(b"\x1b[?69h");
    assert_eq!(t.line_attr(0), vt520_core::LineAttr::Single);
    t.feed(b"\x1b#6");
    assert_eq!(t.line_attr(0), vt520_core::LineAttr::Single);
}

#[test]
fn declrmm_survives_soft_reset() {
    // esctest DECSET_DECLRMM_ModeNotResetByDECSTR; manual Table 5-6 does not list DECLRMM.
    let mut t = term("\x1b[?69h\x1b[!p\x1b[?69$p");
    assert_eq!(reply(&mut t), "\x1b[?69;1$y");
}

#[test]
fn dechccm_is_permanently_reset() {
    // Manual Table 5-3: ?60 DECHCCM is marked "always reset ... cannot be changed", which DECRPM reports as 4.
    // esctest DECRQM_DEC_DECHCCM.
    let mut t = term("[?60$p[?60h[?60$p[?60l[?60$p");
    assert_eq!(reply(&mut t), "[?60;4$y[?60;4$y[?60;4$y");
}

#[test]
fn level_gating() {
    // esctest DECSCL tests: DECRQM needs level 3, DECLRMM level 4, DECNCSM level 5.
    let mut t = term("\x1b[62;1\"p\x1b[?7$p");
    assert_eq!(reply(&mut t), "");
    let mut t = term("\x1b[63;1\"p\x1b[?69$p");
    assert_eq!(reply(&mut t), "\x1b[?69;0$y");
    let mut t = term("\x1b[64;1\"p\x1b[?95$p");
    assert_eq!(reply(&mut t), "\x1b[?95;0$y");
    let mut t = term("\x1b[65;1\"p\x1b[?95$p");
    assert_eq!(reply(&mut t), "\x1b[?95;2$y");
}

#[test]
fn guarded_areas_protect_from_ed_el_ech_but_not_from_selective_erase() {
    // SPA/EPA are listed in the manual's C1 table without a description; semantics follow esctest.
    let t = term("ab\x1bVc\x1bW\x1b[1;1H\x1b[J");
    assert_eq!(t.line_text(0), "  c");
    let t = term("ab\x1bVc\x1bW\x1b[1;1H\x1b[?J");
    assert_eq!(t.line_text(0), "");
    // ED 2 erases the complete display (manual).
    let t = term("ab\x1bVc\x1bW\x1b[2J");
    assert_eq!(t.line_text(0), "");
}

#[test]
fn ich_and_dch_ignore_top_bottom_margins() {
    let t = term("\x1b[5;10rabcdef\x1b[1;3H\x1b[P");
    assert_eq!(t.line_text(0), "abdef");
}

#[test]
fn checksum_report_format() {
    // Manual, DECRQCRA/DECCKSR: reply is DCS Pid ! ~ xxxx ST. The algorithm is not in the manual;
    // this checks the DEC convention assumed by esctest (negated 16-bit sum).
    let mut t = term("a\x1b[7;1;1;1;1;1*y");
    assert_eq!(reply(&mut t), "\x1bP7!~FF9F\x1b\\");
    // Pp = 0 means all pages (manual), whatever the rectangle.
    t.feed(b"\x1b[8;0;1;1;1;1*y");
    let r = reply(&mut t);
    assert!(r.starts_with("\x1bP8!~") && r.ends_with("\x1b\\"));
    assert_ne!(r, "\x1bP8!~FF9F\x1b\\");
}

#[test]
fn device_status_reports() {
    let mut t = term("\x1b[?75n\x1b[?26n\x1b[?6n");
    assert_eq!(reply(&mut t), "\x1b[?70n\x1b[?27;1;0;5n\x1b[?1;1;1R");
    // The keyboard report has no status parameter below VT level 4.
    t.feed(b"\x1b[63;1\"p\x1b[?26n");
    assert_eq!(reply(&mut t), "\x1b[?27;1n");
}

#[test]
fn decrqss_reports_conformance_level() {
    let mut t = term("\x1bP$q\"p\x1b\\");
    assert_eq!(reply(&mut t), "\x1bP1$r65;1\"p\x1b\\");
}
