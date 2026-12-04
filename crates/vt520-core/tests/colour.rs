//! ANSI colour: SGR 30-37, 40-47, 90-97, 100-107, 38/48 (256-colour and true colour, with `;` and `:`),
//! and background-colour erase. The VT520 manual has no colour, so these follow xterm; the behaviour
//! that is a choice (background-colour erase) is marked `TODO(verify)` in the core.

use vt520_core::{Attr, Cell, Color, Terminal};

fn term(input: &str) -> Terminal {
    let mut t = Terminal::new();
    t.feed(input.as_bytes());
    t
}

fn reply(t: &mut Terminal) -> String {
    t.take_output().iter().map(|&b| char::from(b)).collect()
}

fn fg(t: &Terminal, row: usize, col: usize) -> Color {
    t.cell(row, col).attr.fg
}

fn bg(t: &Terminal, row: usize, col: usize) -> Color {
    t.cell(row, col).attr.bg
}

fn is_blank_with_bg(c: &Cell, color: Color) -> bool {
    c.ch == ' ' && c.attr.bg == color && c.attr.fg == Color::Default && c.attr.flags == 0
}

#[test]
fn standard_and_bright_colours_set_foreground_and_background() {
    for n in 0..8u8 {
        let t = term(&format!("\x1b[{}mA", 30 + n));
        assert_eq!(fg(&t, 0, 0), Color::Indexed(n), "SGR {}", 30 + n);
        let t = term(&format!("\x1b[{}mA", 40 + n));
        assert_eq!(bg(&t, 0, 0), Color::Indexed(n), "SGR {}", 40 + n);
        let t = term(&format!("\x1b[{}mA", 90 + n));
        assert_eq!(fg(&t, 0, 0), Color::Indexed(n + 8), "SGR {}", 90 + n);
        let t = term(&format!("\x1b[{}mA", 100 + n));
        assert_eq!(bg(&t, 0, 0), Color::Indexed(n + 8), "SGR {}", 100 + n);
    }
}

#[test]
fn codes_39_and_49_restore_the_default_colours() {
    let t = term("\x1b[31;42mA\x1b[39mB\x1b[49mC");
    assert_eq!((fg(&t, 0, 0), bg(&t, 0, 0)), (Color::Indexed(1), Color::Indexed(2)));
    assert_eq!((fg(&t, 0, 1), bg(&t, 0, 1)), (Color::Default, Color::Indexed(2)));
    assert_eq!((fg(&t, 0, 2), bg(&t, 0, 2)), (Color::Default, Color::Default));
}

#[test]
fn colours_combine_with_the_monochrome_attributes() {
    let t = term("\x1b[1;4;33;44mA");
    let a = t.cell(0, 0).attr;
    assert!(a.has(Attr::BOLD) && a.has(Attr::UNDERLINE));
    assert_eq!((a.fg, a.bg), (Color::Indexed(3), Color::Indexed(4)));
}

#[test]
fn indexed_and_true_colour_in_semicolon_and_colon_forms_agree() {
    let semi = term("\x1b[38;5;196;48;5;21mA");
    let colon = term("\x1b[38:5:196;48:5:21mA");
    for t in [&semi, &colon] {
        assert_eq!((fg(t, 0, 0), bg(t, 0, 0)), (Color::Indexed(196), Color::Indexed(21)));
    }
    let a = term("\x1b[38;2;1;2;3;48;2;250;251;252mA");
    let b = term("\x1b[38:2:1:2:3;48:2:250:251:252mA");
    let c = term("\x1b[38:2::1:2:3;48:2::250:251:252mA");
    for t in [&a, &b, &c] {
        assert_eq!(fg(t, 0, 0), Color::Rgb(1, 2, 3));
        assert_eq!(bg(t, 0, 0), Color::Rgb(250, 251, 252));
    }
}

#[test]
fn a_colour_does_not_swallow_the_codes_after_it() {
    let t = term("\x1b[38;5;9;1;4mA\x1b[0m\x1b[38:2::9:8:7;5mB");
    assert_eq!(fg(&t, 0, 0), Color::Indexed(9));
    assert!(t.cell(0, 0).attr.has(Attr::BOLD) && t.cell(0, 0).attr.has(Attr::UNDERLINE));
    assert_eq!(fg(&t, 0, 1), Color::Rgb(9, 8, 7));
    assert!(t.cell(0, 1).attr.has(Attr::BLINK));
}

#[test]
fn truncated_or_invalid_colours_change_nothing_and_end_the_sequence() {
    for seq in ["\x1b[38;5mA", "\x1b[38;2;1;2mA", "\x1b[38mA", "\x1b[38;5;300mA", "\x1b[38:2:1:2mA", "\x1b[48;7;1mA"] {
        let t = term(seq);
        let a = t.cell(0, 0).attr;
        assert_eq!(a, Attr::default(), "{seq:?}");
    }
    // The parameters after a bad colour are dropped (so the `5` is not read as blink), as in xterm.
    let t = term("\x1b[1;38;5mA");
    assert!(t.cell(0, 0).attr.has(Attr::BOLD) && !t.cell(0, 0).attr.has(Attr::BLINK));
}

#[test]
fn underline_colour_is_skipped_not_misread() {
    // 58 sets an underline colour. It is not drawn, but its `5` must not turn blink on.
    let t = term("\x1b[58;5;1;4mA\x1b[0m\x1b[58:2::1:2:3mB");
    assert!(t.cell(0, 0).attr.has(Attr::UNDERLINE) && !t.cell(0, 0).attr.has(Attr::BLINK));
    assert_eq!(t.cell(0, 1).attr.flags, 0);
}

#[test]
fn underline_style_sub_parameters_are_understood() {
    let t = term("\x1b[4:3mA\x1b[4:0mB");
    assert!(t.cell(0, 0).attr.has(Attr::UNDERLINE));
    assert!(!t.cell(0, 1).attr.has(Attr::UNDERLINE));
}

#[test]
fn a_colon_in_any_other_sequence_still_makes_it_ignored() {
    let t = term("\x1b[5;5H\x1b[1:2H");
    assert_eq!(t.cursor(), (4, 4));
    let t = term("\x1b[5;5H\x1b[1:2 PA");
    assert_eq!(t.cursor(), (4, 5), "the sequence was ignored and the A printed");
}

#[test]
fn reset_clears_colours() {
    let t = term("\x1b[31;42m\x1b[0mA\x1b[32m\x1b[mB");
    assert_eq!(t.cell(0, 0).attr, Attr::default());
    assert_eq!(t.cell(0, 1).attr, Attr::default());
    let t = term("\x1b[31;42m\x1bcA");
    assert_eq!(t.cell(0, 0).attr, Attr::default(), "RIS");
    let t = term("\x1b[31;42m\x1b[!pA");
    assert_eq!(t.cell(0, 0).attr, Attr::default(), "DECSTR");
}

#[test]
fn decsc_and_decrc_round_trip_colour() {
    let t = term("\x1b[31;44m\x1b7\x1b[0m\x1b8A");
    assert_eq!((fg(&t, 0, 0), bg(&t, 0, 0)), (Color::Indexed(1), Color::Indexed(4)));
    // Nothing saved: the default rendition.
    let t = term("\x1b[31;44m\x1b8A");
    assert_eq!(t.cell(0, 0).attr, Attr::default());
}

#[test]
fn erase_in_display_and_line_use_the_current_background() {
    let red = Color::Indexed(1);
    let mut t = term("abc\x1b[41m\x1b[1;2H\x1b[K");
    assert_eq!(t.line_text(0), "a");
    assert!(is_blank_with_bg(t.cell(0, 1), red) && is_blank_with_bg(t.cell(0, 5), red));
    assert_eq!(bg(&t, 0, 0), Color::Default, "text left alone");
    t.feed(b"\x1b[0m\x1b[44m\x1b[2J");
    let blue = Color::Indexed(4);
    assert!(is_blank_with_bg(t.cell(0, 0), blue) && is_blank_with_bg(t.cell(10, 40), blue));
    // Foreground colour and flags do not carry into the blanks.
    let t = term("\x1b[1;31;42m\x1b[2J");
    assert!(is_blank_with_bg(t.cell(3, 3), Color::Indexed(2)));
}

#[test]
fn ech_ich_and_dch_use_the_current_background() {
    let red = Color::Indexed(1);
    let t = term("abcdef\x1b[41m\x1b[1;2H\x1b[2X");
    assert!(is_blank_with_bg(t.cell(0, 1), red) && is_blank_with_bg(t.cell(0, 2), red));
    assert_eq!(bg(&t, 0, 3), Color::Default);
    let t = term("abcdef\x1b[41m\x1b[1;2H\x1b[2@");
    assert_eq!(t.line_text(0), "a  bcdef");
    assert!(is_blank_with_bg(t.cell(0, 1), red) && is_blank_with_bg(t.cell(0, 2), red));
    let t = term("abcdef\x1b[41m\x1b[1;2H\x1b[2P");
    assert_eq!(t.line_text(0), "adef");
    assert!(is_blank_with_bg(t.cell(0, 79), red), "the cells vacated at the right edge");
}

#[test]
fn insert_and_delete_line_and_scrolling_use_the_current_background() {
    let green = Color::Indexed(2);
    let t = term("one\r\ntwo\r\nthree\x1b[42m\x1b[2;1H\x1b[L");
    assert_eq!(t.line_text(1), "");
    assert!(is_blank_with_bg(t.cell(1, 0), green) && is_blank_with_bg(t.cell(1, 79), green));
    assert_eq!(t.line_text(2), "two");
    let t = term("one\r\ntwo\r\nthree\x1b[42m\x1b[2;1H\x1b[M");
    assert_eq!(t.line_text(1), "three");
    assert!(is_blank_with_bg(t.cell(23, 0), green), "the line that scrolled in at the bottom");
    // A line feed at the bottom of the screen.
    let t = term("\x1b[42m\x1b[24;1H\n");
    assert!(is_blank_with_bg(t.cell(23, 0), green));
    // Scroll up and down (SU/SD).
    let t = term("x\x1b[42m\x1b[S");
    assert!(is_blank_with_bg(t.cell(23, 5), green));
    let t = term("x\x1b[42m\x1b[T");
    assert!(is_blank_with_bg(t.cell(0, 5), green));
}

#[test]
fn rectangular_erase_and_decaln_keep_their_plain_blanks() {
    let t = term("abc\x1b[41m\x1b[1;1;1;3$z");
    assert_eq!(t.cell(0, 0).attr, Attr::default());
    let t = term("\x1b[41m\x1b#8");
    assert_eq!(t.cell(0, 0).ch, 'E');
    assert_eq!(t.cell(0, 0).attr, Attr::default());
}

#[test]
fn deccara_and_decrara_leave_colour_alone() {
    let t = term("\x1b[31;42mabc\x1b[0m\x1b[1;1;1;3;1;4$r\x1b[1;1;1;3;1$t");
    assert_eq!((fg(&t, 0, 0), bg(&t, 0, 0)), (Color::Indexed(1), Color::Indexed(2)));
    assert!(t.cell(0, 0).attr.has(Attr::BOLD) == false, "set then toggled off");
    let t = term("\x1b[31;42mabc\x1b[0m\x1b[1;1;1;3;1;4$r");
    assert!(t.cell(0, 1).attr.has(Attr::BOLD) && t.cell(0, 1).attr.has(Attr::UNDERLINE));
    assert_eq!((fg(&t, 0, 1), bg(&t, 0, 1)), (Color::Indexed(1), Color::Indexed(2)));
}

#[test]
fn decrqss_reports_colours() {
    let mut t = term("\x1b[1;31;42m\x1bP$qm\x1b\\");
    assert_eq!(reply(&mut t), "\x1bP1$r0;1;31;42m\x1b\\");
    let mut t = term("\x1b[95;104m\x1bP$qm\x1b\\");
    assert_eq!(reply(&mut t), "\x1bP1$r0;95;104m\x1b\\");
    let mut t = term("\x1b[38;5;200;48;2;1;2;3m\x1bP$qm\x1b\\");
    assert_eq!(reply(&mut t), "\x1bP1$r0;38;5;200;48;2;1;2;3m\x1b\\");
}
