//! Mouse selection of screen text, for copying.

use vt520_core::Terminal;

/// A selection between two cells, each (row, column), 0-based. `anchor` is where the drag began.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: (usize, usize),
    pub end: (usize, usize),
}

impl Selection {
    pub fn at(cell: (usize, usize)) -> Self {
        Selection { anchor: cell, end: cell }
    }

    /// (start, end) in reading order.
    pub fn ordered(&self) -> ((usize, usize), (usize, usize)) {
        if self.anchor <= self.end { (self.anchor, self.end) } else { (self.end, self.anchor) }
    }

    pub fn contains(&self, row: usize, col: usize) -> bool {
        let (a, b) = self.ordered();
        (row, col) >= a && (row, col) <= b
    }

    /// The selected text: rows joined by newlines, trailing blanks on each row dropped.
    pub fn text(&self, term: &Terminal) -> String {
        let (a, b) = self.ordered();
        let cols = term.cols();
        let mut lines = Vec::new();
        for row in a.0..=b.0.min(term.rows().saturating_sub(1)) {
            let visible = if term.line_attr(row).is_double() { cols / 2 } else { cols };
            let c0 = if row == a.0 { a.1 } else { 0 };
            let c1 = if row == b.0 { b.1 } else { visible.saturating_sub(1) };
            let mut line = String::new();
            for col in c0..=c1.min(visible.saturating_sub(1)) {
                let ch = term.cell(row, col).ch;
                // Soft-font characters have no text form.
                line.push(if (ch as u32) >= vt520_core::charset::DRCS_BASE as u32 { '?' } else { ch });
            }
            lines.push(line.trim_end().to_string());
        }
        lines.join("\n")
    }
}

/// The run of non-blank characters around a cell (double-click), or just the cell if it is blank.
pub fn word_at(term: &Terminal, row: usize, col: usize) -> Selection {
    let visible = if term.line_attr(row).is_double() { term.cols() / 2 } else { term.cols() };
    let blank = |c: usize| term.cell(row, c).ch == ' ';
    let col = col.min(visible.saturating_sub(1));
    if blank(col) {
        return Selection::at((row, col));
    }
    let mut start = col;
    while start > 0 && !blank(start - 1) {
        start -= 1;
    }
    let mut end = col;
    while end + 1 < visible && !blank(end + 1) {
        end += 1;
    }
    Selection { anchor: (row, start), end: (row, end) }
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
}
