//! Scroll-back: lines that scroll off the top of the screen are kept.

use vt520_core::Terminal;

/// A terminal of 5 rows with `n` numbered lines written to it.
fn filled(n: usize) -> Terminal {
    let mut t = Terminal::new();
    t.resize_window(80, 5);
    for i in 1..=n {
        t.feed(format!("line {i}\r\n").as_bytes());
    }
    t
}

fn text_of(t: &Terminal, id: usize) -> String {
    let s: String = (0..t.cols()).map(|c| t.cell_at_line(id, c).ch).collect();
    s.trim_end().to_string()
}

#[test]
fn lines_that_scroll_off_the_top_are_kept_in_order() {
    let t = filled(12);
    // 12 lines and the cursor on a blank line: 5 rows show 9..12 and a blank, so 8 have scrolled off.
    assert_eq!(t.history_len(), 8);
    assert_eq!(t.scrolled_total(), 8);
    assert_eq!(text_of(&t, t.first_line()), "line 1");
    assert_eq!(text_of(&t, t.scrolled_total() - 1), "line 8");
    assert_eq!(text_of(&t, t.scrolled_total()), "line 9", "the screen follows the history");
    assert_eq!(t.line_text(0), "line 9");
}

#[test]
fn the_cursor_and_screen_are_untouched_by_history() {
    let t = filled(12);
    assert_eq!(t.cursor(), (4, 0));
    assert_eq!(t.line_text(3), "line 12");
}

#[test]
fn the_oldest_lines_go_first_when_the_limit_is_reached() {
    let mut t = Terminal::new();
    t.resize_window(80, 5);
    t.set_scrollback_limit(3);
    for i in 1..=12 {
        t.feed(format!("line {i}\r\n").as_bytes());
    }
    assert_eq!(t.history_len(), 3);
    assert_eq!(t.scrolled_total(), 8, "evicted lines are still counted, so line numbers stay put");
    assert_eq!(text_of(&t, t.first_line()), "line 6");
    assert_eq!(text_of(&t, 0), "", "line 1 is gone");
    t.set_scrollback_limit(1);
    assert_eq!(t.history_len(), 1);
    assert_eq!(text_of(&t, t.first_line()), "line 8");
}

#[test]
fn a_limit_of_zero_keeps_nothing() {
    let mut t = Terminal::new();
    t.resize_window(80, 5);
    t.set_scrollback_limit(0);
    for i in 1..=12 {
        t.feed(format!("line {i}\r\n").as_bytes());
    }
    assert_eq!(t.history_len(), 0);
}

#[test]
fn only_a_whole_screen_scroll_is_kept() {
    // A scrolling region that does not start at the top, and deleting lines, are not scroll-back.
    let mut t = Terminal::new();
    t.resize_window(80, 5);
    t.feed(b"\x1b[2;4r\x1b[4;1H");
    for _ in 0..6 {
        t.feed(b"x\r\n");
    }
    assert_eq!(t.history_len(), 0, "region");
    t.feed(b"\x1b[r\x1b[1;1Hkeep\x1b[1;1H\x1b[M\x1b[M");
    assert_eq!(t.history_len(), 0, "delete line");
}

#[test]
fn line_numbers_stay_with_their_text_while_it_scrolls() {
    let mut t = filled(12);
    let id = t.scrolled_total() + 1; // "line 10" on screen row 1
    assert_eq!(text_of(&t, id), "line 10");
    t.feed(b"more\r\nmore\r\nmore\r\n");
    assert_eq!(text_of(&t, id), "line 10", "now in the scroll-back");
}

#[test]
fn a_new_connection_keeps_what_was_on_the_screen() {
    let mut t = Terminal::new();
    t.resize_window(80, 5);
    t.feed(b"first\r\nsecond");
    let before = t.history_len();
    t.reset_keeping_size();
    assert_eq!(t.line_text(0), "", "the screen is cleared");
    assert_eq!(t.history_len(), before + 2);
    assert_eq!(text_of(&t, t.scrolled_total() - 1), "second");
    assert_eq!(text_of(&t, t.scrolled_total() - 2), "first");
}

#[test]
fn a_blank_screen_adds_nothing_to_the_history() {
    let mut t = Terminal::new();
    t.reset_keeping_size();
    assert_eq!(t.history_len(), 0);
}

#[test]
fn shrinking_the_window_scrolls_the_top_lines_into_history() {
    let mut t = Terminal::new();
    t.resize_window(80, 10);
    t.feed(b"a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng");
    assert_eq!(t.cursor().0, 6);
    t.resize_window(80, 5);
    assert_eq!(t.history_len(), 2);
    assert_eq!(text_of(&t, t.first_line()), "a");
    assert_eq!(t.line_text(0), "c");
    assert_eq!(t.line_text(t.cursor().0), "g", "the cursor is still on its line");
}

#[test]
fn trailing_blanks_are_not_stored_but_cells_read_back_blank() {
    let t = filled(12);
    let id = t.first_line();
    assert_eq!(t.cell_at_line(id, 200).ch, ' ');
    assert_eq!(t.cell_at_line(id + 10_000, 0).ch, ' ', "past the screen");
}
