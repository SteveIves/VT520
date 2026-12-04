use vt520_core::{Attr, LineAttr, Terminal};

fn term(input: &str) -> Terminal {
    let mut t = Terminal::new();
    t.feed(input.as_bytes());
    t
}

fn reply(t: &mut Terminal) -> String {
    String::from_utf8(t.take_output()).unwrap()
}

#[test]
fn prints_and_wraps_only_with_autowrap() {
    let t = term(&format!("{}XY", "a".repeat(80)));
    // Autowrap is off by default: the last column is overwritten.
    assert_eq!(t.line_text(0).len(), 80);
    assert_eq!(t.cell(0, 79).ch, 'Y');
    assert_eq!(t.cursor(), (0, 79));

    let t = term(&format!("\x1b[?7h{}XY", "a".repeat(80)));
    assert_eq!(t.cell(0, 79).ch, 'a');
    assert_eq!(t.cell(1, 0).ch, 'X');
    assert_eq!(t.line_text(1), "XY");
    assert_eq!(t.cursor(), (1, 2));
}

#[test]
fn wrap_pending_is_cancelled_by_cursor_movement() {
    let t = term(&format!("\x1b[?7h{}\x1b[DZ", "a".repeat(80)));
    // After printing in col 80 the wrap is pending; CUB cancels it and moves left.
    assert_eq!(t.cell(0, 78).ch, 'Z');
}

#[test]
fn cursor_addressing_and_origin_mode() {
    let t = term("\x1b[5;10Hx");
    assert_eq!(t.cell(4, 9).ch, 'x');

    let t = term("\x1b[3;10r\x1b[?6h\x1b[1;1Hx");
    assert_eq!(t.cell(2, 0).ch, 'x');
    // Origin mode clamps to the bottom margin.
    let t = term("\x1b[3;10r\x1b[?6h\x1b[99;1Hx");
    assert_eq!(t.cell(9, 0).ch, 'x');
}

#[test]
fn invalid_margins_are_ignored() {
    let mut t = term("\x1b[10;5r\x1b[2;2H");
    t.feed(&[b'\n'; 30]);
    // Margins stayed full-screen, so the cursor sits on the last row.
    assert_eq!(t.cursor().0, 23);
}

#[test]
fn scrolls_within_margins() {
    let mut t = term("\x1b[1;1Hone\x1b[2;1Htwo\x1b[3;1Hthree\x1b[4;1Hfour");
    t.feed(b"\x1b[2;3r\x1b[3;1H\n");
    assert_eq!(t.line_text(0), "one");
    assert_eq!(t.line_text(1), "three");
    assert_eq!(t.line_text(2), "");
    assert_eq!(t.line_text(3), "four");
}

#[test]
fn erase_in_display_and_line() {
    let t = term("abc\r\ndef\r\nghi\x1b[2;2H\x1b[J");
    assert_eq!(t.line_text(0), "abc");
    assert_eq!(t.line_text(1), "d");
    assert_eq!(t.line_text(2), "");
    let t = term("abcdef\x1b[1;3H\x1b[1K");
    assert_eq!(t.line_text(0), "   def");
}

#[test]
fn selective_erase_respects_protection() {
    let t = term("\x1b[1\"qab\x1b[0\"qcd\x1b[1;1H\x1b[?2K");
    assert_eq!(t.line_text(0), "ab");
    // Ordinary erase clears protected cells too.
    let t = term("\x1b[1\"qab\x1b[0\"qcd\x1b[1;1H\x1b[2K");
    assert_eq!(t.line_text(0), "");
}

#[test]
fn insert_and_delete() {
    let t = term("abcdef\x1b[1;3H\x1b[2@");
    assert_eq!(t.line_text(0), "ab  cdef");
    let t = term("abcdef\x1b[1;3H\x1b[2P");
    assert_eq!(t.line_text(0), "abef");
    let t = term("one\r\ntwo\r\nthree\x1b[2;1H\x1b[L");
    assert_eq!(t.line_text(1), "");
    assert_eq!(t.line_text(2), "two");
    let t = term("one\r\ntwo\r\nthree\x1b[2;1H\x1b[M");
    assert_eq!(t.line_text(1), "three");
}

#[test]
fn sgr_attributes() {
    let t = term("\x1b[1;4mA\x1b[0mB\x1b[7mC\x1b[27mD");
    assert!(t.cell(0, 0).attr.has(Attr::BOLD));
    assert!(t.cell(0, 0).attr.has(Attr::UNDERLINE));
    assert_eq!(t.cell(0, 1).attr, Attr::default());
    assert!(t.cell(0, 2).attr.has(Attr::REVERSE));
    assert!(!t.cell(0, 3).attr.has(Attr::REVERSE));
}

#[test]
fn tabs() {
    let t = term("a\tb\tc");
    assert_eq!(t.cell(0, 8).ch, 'b');
    assert_eq!(t.cell(0, 16).ch, 'c');
    let t = term("\x1b[3g\x1b[1;5H\x1bH\x1b[1;1H\tx");
    assert_eq!(t.cell(0, 4).ch, 'x');
}

#[test]
fn line_drawing_charset() {
    let t = term("\x1b(0lqk\x1b(Bq");
    assert_eq!(t.line_text(0), "┌─┐q");
}

#[test]
fn device_attributes() {
    let mut t = term("\x1b[c");
    assert_eq!(reply(&mut t), "\x1b[?65;1;2;7;9;12;18;19;21;23;24;42;44;45;46c");
    t.feed(b"\x1b[>c");
    assert_eq!(reply(&mut t), "\x1b[>64;20;1c");
    t.feed(b"\x1b[0c\x1b[5n");
    assert_eq!(reply(&mut t), "\x1b[?65;1;2;7;9;12;18;19;21;23;24;42;44;45;46c\x1b[0n");
}

#[test]
fn eight_bit_replies_after_s8c1t() {
    let mut t = term("\x1b G\x1b[6n");
    assert_eq!(t.take_output(), b"\x9b1;1R");
}

#[test]
fn cursor_position_report_uses_origin() {
    let mut t = term("\x1b[3;10r\x1b[?6h\x1b[2;4H\x1b[6n");
    assert_eq!(reply(&mut t), "\x1b[2;4R");
}

#[test]
fn mode_requests() {
    let mut t = term("\x1b[?7h\x1b[?7$p\x1b[?6$p\x1b[4$p\x1b[?9999$p");
    assert_eq!(reply(&mut t), "\x1b[?7;1$y\x1b[?6;2$y\x1b[4;2$y\x1b[?9999;0$y");
}

#[test]
fn decrqss() {
    let mut t = term("\x1b[2;20r\x1bP$qr\x1b\\");
    assert_eq!(reply(&mut t), "\x1bP1$r2;20r\x1b\\");
    t.feed(b"\x1b[1;7m\x1bP$qm\x1b\\");
    assert_eq!(reply(&mut t), "\x1bP1$r0;1;7m\x1b\\");
    t.feed(b"\x1bP$qzz\x1b\\");
    assert_eq!(reply(&mut t), "\x1bP0$r\x1b\\");
}

#[test]
fn save_and_restore_cursor() {
    let t = term("\x1b[5;5H\x1b[1m\x1b7\x1b[1;1H\x1b[0m\x1b8x");
    assert_eq!(t.cell(4, 4).ch, 'x');
    assert!(t.cell(4, 4).attr.has(Attr::BOLD));
}

#[test]
fn rectangular_operations() {
    let t = term("\x1b[2;2H\x1b[0m\x1b[42;3;3;5;5$x");
    // 42 is '*'
    assert_eq!(t.cell(2, 2).ch, '*');
    assert_eq!(t.cell(4, 4).ch, '*');
    assert_eq!(t.cell(1, 1).ch, ' ');
    assert_eq!(t.cursor(), (1, 1));
    let t = term("\x1b[42;1;1;3;3$x\x1b[1;1;2;2$z");
    assert_eq!(t.cell(0, 0).ch, ' ');
    assert_eq!(t.cell(2, 2).ch, '*');
    let t = term("abc\r\ndef\x1b[1;1;2;3;1;4;5;1$v");
    assert_eq!(t.line_text(3), "    abc");
    assert_eq!(t.line_text(4), "    def");
}

#[test]
fn alignment_test_pattern() {
    let t = term("\x1b#8");
    assert_eq!(t.line_text(0), "E".repeat(80));
    assert_eq!(t.line_text(23), "E".repeat(80));
    assert_eq!(t.cursor(), (0, 0));
}

#[test]
fn double_width_lines_halve_the_columns() {
    let t = term("\x1b#6abc");
    assert_eq!(t.line_attr(0), LineAttr::DoubleWidth);
    let t = term(&format!("\x1b#6\x1b[?7h{}", "a".repeat(41)));
    assert_eq!(t.cell(1, 0).ch, 'a');
}

#[test]
fn column_mode_switch_clears_screen() {
    let t = term("hello\x1b[?3h");
    assert_eq!(t.cols(), 132);
    assert_eq!(t.line_text(0), "");
    let t = term("hello\x1b[?95h\x1b[?3h");
    assert_eq!(t.line_text(0), "hello");
}

#[test]
fn soft_reset_restores_defaults() {
    let mut t = term("\x1b[?7h\x1b[?6h\x1b[2;5r\x1b[!p");
    t.feed(b"\x1b[?7$p\x1b[?6$p");
    assert_eq!(reply(&mut t), "\x1b[?7;2$y\x1b[?6;2$y");
}

#[test]
fn vt52_mode() {
    let mut t = term("\x1b[?2l\x1bY%)x\x1bZ");
    assert_eq!(t.cell(5, 9).ch, 'x');
    assert_eq!(reply(&mut t), "\x1b/Z");
    t.feed(b"\x1b<ab");
    assert_eq!(t.cell(5, 10).ch, 'a');
}

#[test]
fn control_strings_are_swallowed() {
    let t = term("a\x1b]2;title\x1b\\b");
    assert_eq!(t.line_text(0), "ab");
    let t = term("a\x1bPjunk\x1b\\b");
    assert_eq!(t.line_text(0), "ab");
}

#[test]
fn c1_controls_in_8bit() {
    let mut t = Terminal::new();
    t.feed(b"\x9b2;3Hx");
    assert_eq!(t.cell(1, 2).ch, 'x');
}

#[test]
fn decrc_defaults_when_nothing_saved() {
    let t = term("\x1b[5;5Hx\x1b8y");
    assert_eq!(t.cell(0, 0).ch, 'y');
}

#[test]
fn rep_repeats_last_character() {
    let t = term("a\x1b[3b");
    assert_eq!(t.line_text(0), "aaaa");
}

#[test]
fn page_size_changes() {
    let mut t = term("\x1b[36t");
    assert_eq!(t.rows(), 36);
    t.feed(b"\x1b[30t");
    assert_eq!(t.rows(), 36);
    t.feed(b"\x1b[99t");
    assert_eq!(t.rows(), 72);
}

#[test]
fn window_operations_below_24_do_not_change_the_page_size() {
    // ConPTY reports a resize as CSI 8 ; rows ; cols t, which is not DECSLPP.
    let mut t = term("\x1b[36t");
    t.feed(b"\x1b[8;50;120t\x1b[1t\x1b[0t");
    assert_eq!(t.rows(), 36);
}
