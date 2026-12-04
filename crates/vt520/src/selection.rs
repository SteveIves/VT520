//! Mouse selection of screen text, for copying.
//!
//! Cells are named by line number and column. A line keeps its number as it scrolls up the screen
//! and into the scroll-back (`Terminal::scrolled_total`), so a selection stays on its text while the
//! view is scrolled and while new output arrives.

use vt520_core::Terminal;

/// A selection between two cells, each (line number, column), the column 0-based. `anchor` is where
/// the drag began.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: (usize, usize),
    pub end: (usize, usize),
}

/// How many columns of line `id` are shown (double-width lines show half).
fn visible_cols(term: &Terminal, id: usize) -> usize {
    if term.line_attr_at_line(id).is_double() { term.cols() / 2 } else { term.cols() }
}

impl Selection {
    pub fn at(cell: (usize, usize)) -> Self {
        Selection { anchor: cell, end: cell }
    }

    /// (start, end) in reading order.
    pub fn ordered(&self) -> ((usize, usize), (usize, usize)) {
        if self.anchor <= self.end { (self.anchor, self.end) } else { (self.end, self.anchor) }
    }

    pub fn contains(&self, line: usize, col: usize) -> bool {
        let (a, b) = self.ordered();
        (line, col) >= a && (line, col) <= b
    }

    /// The selected text: lines joined by newlines, trailing blanks on each line dropped. Lines that
    /// have been dropped from the scroll-back contribute nothing.
    pub fn text(&self, term: &Terminal) -> String {
        let (a, b) = self.ordered();
        let mut lines = Vec::new();
        for id in a.0.max(term.first_line())..=b.0.min(term.last_line()) {
            let visible = visible_cols(term, id);
            let c0 = if id == a.0 { a.1 } else { 0 };
            let c1 = if id == b.0 { b.1 } else { visible.saturating_sub(1) };
            let mut line = String::new();
            for col in c0..=c1.min(visible.saturating_sub(1)) {
                let ch = term.cell_at_line(id, col).ch;
                // Soft-font characters have no text form.
                line.push(if (ch as u32) >= vt520_core::charset::DRCS_BASE as u32 { '?' } else { ch });
            }
            lines.push(line.trim_end().to_string());
        }
        lines.join("\n")
    }
}

/// The run of non-blank characters around a cell (double-click), or just the cell if it is blank.
pub fn word_at(term: &Terminal, line: usize, col: usize) -> Selection {
    let visible = visible_cols(term, line);
    let blank = |c: usize| term.cell_at_line(line, c).ch == ' ';
    let col = col.min(visible.saturating_sub(1));
    if blank(col) {
        return Selection::at((line, col));
    }
    let mut start = col;
    while start > 0 && !blank(start - 1) {
        start -= 1;
    }
    let mut end = col;
    while end + 1 < visible && !blank(end + 1) {
        end += 1;
    }
    Selection { anchor: (line, start), end: (line, end) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(text: &str) -> Terminal {
        let mut t = Terminal::new();
        t.feed(text.as_bytes());
        t
    }

    #[test]
    fn selection_is_ordered_and_contains_cells_in_reading_order() {
        let s = Selection { anchor: (2, 5), end: (1, 70) };
        assert_eq!(s.ordered(), ((1, 70), (2, 5)));
        assert!(s.contains(1, 79) && s.contains(2, 0) && s.contains(2, 5));
        assert!(!s.contains(1, 69) && !s.contains(2, 6) && !s.contains(0, 10));
    }

    #[test]
    fn text_spans_rows_and_trims_trailing_blanks() {
        let t = term("hello world\r\nsecond line   \r\nthird");
        let s = Selection { anchor: (0, 6), end: (2, 2) };
        assert_eq!(s.text(&t), "world\nsecond line\nthi");
        let single = Selection { anchor: (0, 4), end: (0, 0) };
        assert_eq!(single.text(&t), "hello");
    }

    #[test]
    fn double_click_selects_a_word() {
        let t = term("say hello-there now");
        let s = word_at(&t, 0, 6);
        assert_eq!(s.text(&t), "hello-there");
        assert_eq!(word_at(&t, 0, 3).text(&t), "", "a blank selects nothing visible");
    }

    #[test]
    fn utf8_text_round_trips() {
        let mut t = Terminal::new();
        t.set_utf8(true);
        t.feed("caf\u{e9} \u{e0b0}".as_bytes());
        let s = Selection { anchor: (0, 0), end: (0, 6) };
        assert_eq!(s.text(&t), "caf\u{e9} \u{e0b0}");
    }

    #[test]
    fn text_in_the_scroll_back_can_be_selected_and_follows_the_text() {
        let mut t = Terminal::new();
        t.resize_window(80, 5);
        for i in 1..=12 {
            t.feed(format!("line {i}\r\n").as_bytes());
        }
        // Line 2 is in the scroll-back; select it and part of line 3.
        let id = t.first_line() + 1;
        let s = Selection { anchor: (id, 5), end: (id + 1, 3) };
        assert_eq!(s.text(&t), "2\nline");
        // The cursor has not moved and more output does not move the selection off its text.
        let cursor = t.cursor();
        t.feed(b"x\r\ny\r\n");
        assert_eq!(t.cursor(), cursor);
        assert_eq!(s.text(&t), "2\nline");
        assert_eq!(word_at(&t, id, 1).text(&t), "line");
    }

    #[test]
    fn lines_dropped_from_the_scroll_back_are_not_selected() {
        let mut t = Terminal::new();
        t.resize_window(80, 5);
        t.set_scrollback_limit(2);
        for i in 1..=12 {
            t.feed(format!("line {i}\r\n").as_bytes());
        }
        let s = Selection { anchor: (0, 0), end: (t.scrolled_total() - 1, 20) };
        assert_eq!(s.text(&t), "line 7\nline 8");
    }
}
