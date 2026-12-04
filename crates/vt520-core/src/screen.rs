//! Page memory: cells, lines and pages.

/// Physical width of page memory. The VT520 stores 132 columns per line and 80-column mode simply
/// displays and addresses the first 80. Page memory here is wider so that a window can show more
/// columns than the real terminal could (see `Terminal::resize_window`); host-driven 80/132
/// switching (DECCOLM) is unaffected.
pub const MAX_COLS: usize = 256;

/// A foreground or background colour set by SGR (the VT520 itself is monochrome; this is the
/// ANSI/xterm extension that hosts expect). `Indexed` is the xterm 256-colour palette: 0-7 the standard
/// colours, 8-15 their bright forms, 16-231 a 6x6x6 cube and 232-255 a grey ramp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Color {
    /// The terminal's own colour (what it shows without any SGR colour).
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

/// Visual character attributes: the monochrome flags plus an optional colour pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Attr {
    pub flags: u8,
    pub fg: Color,
    pub bg: Color,
}

impl Attr {
    pub const BOLD: u8 = 1;
    pub const UNDERLINE: u8 = 2;
    pub const BLINK: u8 = 4;
    pub const REVERSE: u8 = 8;
    pub const INVISIBLE: u8 = 16;

    pub fn has(self, flag: u8) -> bool {
        self.flags & flag != 0
    }

    pub fn set(&mut self, flag: u8, on: bool) {
        if on {
            self.flags |= flag;
        } else {
            self.flags &= !flag;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub attr: Attr,
    /// Protected by DECSCA (erasable only by non-selective erase).
    pub protected: bool,
    /// Inside an ISO guarded area (SPA/EPA). Respected by ED, EL and ECH, ignored by DECSED/DECSEL.
    pub guarded: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Cell { ch: ' ', attr: Attr::default(), protected: false, guarded: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineAttr {
    #[default]
    Single,
    /// DECDWL: double-width.
    DoubleWidth,
    /// DECDHL top half.
    DoubleTop,
    /// DECDHL bottom half.
    DoubleBottom,
}

impl LineAttr {
    pub fn is_double(self) -> bool {
        self != LineAttr::Single
    }
}

#[derive(Debug, Clone)]
pub struct Line {
    pub cells: Vec<Cell>,
    pub attr: LineAttr,
}

impl Line {
    pub fn blank() -> Self {
        Line { cells: vec![Cell::default(); MAX_COLS], attr: LineAttr::Single }
    }

    /// A blank line whose cells carry the background colour `bg` (background-colour erase).
    pub fn blank_with(bg: Color) -> Self {
        let cell = Cell { attr: Attr { bg, ..Attr::default() }, ..Cell::default() };
        Line { cells: vec![cell; MAX_COLS], attr: LineAttr::Single }
    }
}

#[derive(Debug, Clone)]
pub struct Page {
    pub lines: Vec<Line>,
}

impl Page {
    pub fn new(rows: usize) -> Self {
        Page { lines: (0..rows).map(|_| Line::blank()).collect() }
    }

    pub fn rows(&self) -> usize {
        self.lines.len()
    }

    pub fn resize(&mut self, rows: usize) {
        self.lines.resize_with(rows, Line::blank);
        self.lines.truncate(rows);
    }
}
