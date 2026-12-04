//! The terminal state machine: control functions acting on page memory.
//!
//! Behaviour follows EK-VT520-RM. Where the manual is silent, the choice made is
//! marked `TODO(verify)`.

use std::collections::{BTreeMap, VecDeque};

use crate::charset::{Charset, Nrc};
use crate::drcs::{LoadParams, SoftFonts};
use crate::parser::{Params, Parser, Perform};
use crate::screen::{Attr, Cell, Color, Line, LineAttr, Page, MAX_COLS};

const MIN_WINDOW_COLS: usize = 20;
const MIN_WINDOW_ROWS: usize = 4;
const MAX_WINDOW_ROWS: usize = 200;

/// The Set-Up values the core acts on. A hard reset (RIS) recalls them, as the manual says RIS
/// "replaces all set-up features with their saved settings".
#[derive(Debug, Clone, PartialEq)]
pub struct TerminalConfig {
    pub columns_132: bool,
    pub lines_per_page: usize,
    pub auto_wrap: bool,
    pub new_line: bool,
    pub screen_reverse: bool,
    pub cursor_visible: bool,
    /// DECSCUSR value 1..=4 (1 blinking block, 2 steady block, 3 blinking underline, 4 steady underline).
    pub cursor_style: u8,
    pub smooth_scroll: bool,
    /// DECNCSM: do not clear the screen when the column mode changes.
    pub no_clear_on_column_change: bool,
    pub tx_8bit_c1: bool,
    /// DECNRCM: 7-bit NRCS characters.
    pub nrcs_7bit: bool,
    /// Conformance level 1..=5 (VT100 .. VT500).
    pub level: u8,
    /// Start in VT52 mode.
    pub vt52: bool,
    /// The DECTID value: 0 VT100, 1 VT101, 2 VT102, 5 VT220, 7 VT320, 9 VT420, 10 VT520.
    pub terminal_id: u16,
    /// VT default character set: ISO Latin-1 (true) or DEC Multinational.
    pub default_latin1: bool,
    pub answerback: Vec<u8>,
    pub local_echo: bool,
    pub app_cursor: bool,
    pub app_keypad: bool,
    pub autorepeat: bool,
    pub print_full_page: bool,
    pub print_form_feed: bool,
    pub autoprint: bool,
    /// 0 none, 1 indicator, 2 host-writable.
    pub status_type: u8,
    /// Other private modes with their power-up value (DECRQM-reportable, no behaviour in the core).
    pub private_modes: Vec<(u16, bool)>,
}

impl Default for TerminalConfig {
    /// The factory settings of Table 2-10 for the features the core uses.
    fn default() -> Self {
        TerminalConfig {
            columns_132: false,
            lines_per_page: 24,
            auto_wrap: false,
            new_line: false,
            screen_reverse: false,
            cursor_visible: true,
            cursor_style: 1,
            smooth_scroll: false,
            no_clear_on_column_change: false,
            tx_8bit_c1: false,
            nrcs_7bit: false,
            level: 5,
            vt52: false,
            terminal_id: 10,
            default_latin1: true,
            answerback: Vec::new(),
            local_echo: false,
            app_cursor: false,
            app_keypad: false,
            autorepeat: true,
            print_full_page: true,
            print_form_feed: false,
            autoprint: false,
            status_type: 1,
            private_modes: Vec::new(),
        }
    }
}

/// Lines-per-page values DECSLPP accepts, in ascending order (manual section 5, DECSLPP).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Erase {
    Normal,
    Selective,
    /// ED 2: every cell, guarded or not.
    Force,
    /// DECERA: every cell in a rectangle.
    Rect,
}

/// The most ignored sequences kept between two looks at them.
const UNHANDLED_LIMIT: usize = 64;

const SLPP_VALUES: [usize; 9] = [24, 25, 36, 41, 42, 48, 52, 53, 72];

/// Host-visible modes that have behaviour in the core.
#[derive(Debug, Clone)]
struct Modes {
    kam: bool,
    irm: bool,
    /// SRM set = local echo OFF.
    srm: bool,
    lnm: bool,
    ckm: bool,
    /// DECANM: true = ANSI mode, false = VT52 mode.
    ansi: bool,
    scnm: bool,
    origin: bool,
    autowrap: bool,
    arm: bool,
    tcem: bool,
    /// DECLRMM (a.k.a. DECVSSM): left/right margins enabled.
    lrmm: bool,
    nkm: bool,
    /// DECNCSM: set = do NOT clear the screen when the column mode changes.
    ncsm: bool,
    nrcm: bool,
    /// DECSCLM: smooth scroll.
    smooth: bool,
}

impl Default for Modes {
    fn default() -> Self {
        Modes {
            kam: false,
            irm: false,
            srm: true,
            lnm: false,
            ckm: false,
            ansi: true,
            scnm: false,
            origin: false,
            autowrap: false,
            arm: true,
            tcem: true,
            lrmm: false,
            nkm: false,
            ncsm: false,
            nrcm: false,
            smooth: false,
        }
    }
}

/// Private modes that are recognised and reportable (DECRQM) but have no behaviour here yet,
/// with their power-up value. TODO(verify): defaults against Set-Up factory defaults.
const INERT_PRIVATE_MODES: &[(u16, bool)] = &[
    (18, false),  // DECPFF
    (19, false),  // DECPEX
    (34, false),  // DECRLM
    (35, false),  // DECHEBM
    (36, false),  // DECHEM
    (57, false),  // DECNAKB
    (61, true),   // DECVCCM
    (64, true),   // DECPCCM
    (67, false),  // DECBKM
    (68, false),  // DECKBUM
    (73, false),  // DECXRLM
    (96, false),  // DECRLCM
    (97, true),   // DECCRTSM
    (98, false),  // DECARSM
    (99, false),  // DECMCM
    (100, false), // DECAAM
    (101, false), // DECCANSM
    (102, true),  // DECNULM
    (103, false), // DECHDPXM
    (104, false), // DECESKM
    (106, false), // DECOSCNM
];

#[derive(Debug, Clone)]
struct SavedCursor {
    row: usize,
    col: usize,
    attr: Attr,
    protect: bool,
    origin: bool,
    wrap_pending: bool,
    /// The "wrap flag" of the manual's DECSC description: autowrap on/off.
    autowrap: bool,
    g: [Charset; 4],
    gl: usize,
    gr: usize,
    ss: Option<usize>,
}

/// Main-display state parked while the host-writable status line is the active display.
struct MainDisplay {
    pages: Vec<Page>,
    rows: usize,
    cur_page: usize,
    row: usize,
    col: usize,
    top: usize,
    bottom: usize,
    left: usize,
    right: usize,
    wrap_pending: bool,
}

/// What a collected device control string is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DcsKind {
    /// DECDLD (`DCS ... {`).
    Dld,
    /// DECUDK (`DCS ... |`).
    Udk,
    /// DECPFK and DECPAK (`DCS " x`, `DCS " y`).
    Pfk,
    /// DECDMAC (`DCS ... ! z`).
    Macro,
    /// DECAUPSS (`DCS Pn ! u`).
    Upss,
    /// DECRSPS (`DCS Ps $ t`).
    Rsps,
}

enum Dcs {
    None,
    /// DECRQSS: collecting the request string.
    Rqss(Vec<u8>),
    /// A control string whose data is collected and applied at the string terminator.
    Collect { kind: DcsKind, p: [u16; 8], buf: Vec<u8> },
    Ignore,
}

/// A programmed key (DECPFK).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    /// Function number 0: the key is inoperative.
    Inoperative,
    /// A local terminal function, by function number.
    Local(u16),
    /// A user-defined sequence and its direction (0 normal, 1 local, 2 remote).
    Uds { bytes: Vec<u8>, direction: u8 },
}

/// Bytes shared by all programmable keys (manual, DECUDK and DECPFK).
const KEY_MEMORY: usize = 768;
/// Bytes available for macro definitions (manual, DECDMAC).
const MACRO_MEMORY: usize = 6144;
/// Cap on the bytes collected for one control string.
const DCS_LIMIT: usize = 1 << 16;
/// Lines of scroll-back kept by default (the application sets it from its Preferences).
pub const DEFAULT_SCROLLBACK: usize = 10_000;

pub(crate) struct Core {
    rows: usize,
    cols: usize,
    /// The size the window last gave the display (`resize_window`), kept across a hard reset.
    fitted: Option<(usize, usize)>,
    pages: Vec<Page>,
    cur_page: usize,
    row: usize,
    col: usize,
    wrap_pending: bool,
    attr: Attr,
    protect: bool,
    /// ISO start-of-protected-area active (SPA/EPA).
    spa: bool,
    top: usize,
    bottom: usize,
    left: usize,
    right: usize,
    tabs: [bool; MAX_COLS],
    modes: Modes,
    inert: BTreeMap<u16, bool>,
    g: [Charset; 4],
    gl: usize,
    gr: usize,
    ss: Option<usize>,
    saved: Option<SavedCursor>,
    out: Vec<u8>,
    /// Remember the control sequences that did nothing (for the trace log), up to `UNHANDLED_LIMIT` at a time.
    record_unhandled: bool,
    unhandled: Vec<Vec<u8>>,
    /// Whether DA1 lists ANSI colour (extension 22), which only the VT525 had; see `Terminal::set_reports_colour`.
    reports_colour: bool,
    last_char: Option<char>,
    tx_8bit_c1: bool,
    answerback: Vec<u8>,
    /// Conformance level: 1 = VT100 ... 5 = VT500.
    level: u8,
    /// Terminal ID reported in DA1 (DECTID value).
    terminal_id: u16,
    cursor_style: u8,
    bells: u32,
    dcs: Dcs,
    vt52_dca: Option<Vec<u8>>,
    vt52_graphics: bool,
    c1_enabled: bool,
    /// DECSACE: true = rectangular extent, false = stream (default).
    sace_rect: bool,
    /// DECSSDT: 0 none, 1 indicator, 2 host-writable.
    status_type: u8,
    /// The host-writable status line (one line page).
    status_page: Page,
    /// Parked main display while DECSASD has selected the status line.
    parked: Option<MainDisplay>,
    window_title: String,
    icon_name: String,
    fonts: SoftFonts,
    /// User-preferred supplemental set: (Pn, Dscs). Default DEC Supplemental.
    upss: (u8, Vec<u8>),
    /// DECUDK definitions by (key selector, modifier plane).
    udk: BTreeMap<(u8, u8), Vec<u8>>,
    udk_locked: bool,
    /// DECPFK definitions by (key station, modifier).
    pfk: BTreeMap<(u16, u8), KeyAction>,
    macros: BTreeMap<u8, Vec<u8>>,
    /// Input queued by DECINVM, processed as if received from the host.
    pending: Vec<u8>,
    dlda: u8,
    /// Bytes for the printer, drained by the host application.
    printer_out: Vec<u8>,
    /// Is a printer attached and ready (reported by DSR ?15)?
    printer_ready: Option<bool>,
    /// Autoprint mode (MC ? 5 i).
    autoprint: bool,
    /// Printer controller mode (MC 5 i): host data goes to the printer, not the screen.
    printer_controller: bool,
    /// Printer-to-host session (MC 6 i / MC ? 9 i).
    printer_to_host: bool,
    config: TerminalConfig,
    /// Lines that have scrolled off the top of the main display, oldest first. Trailing blank cells
    /// are not stored (see `push_history`).
    history: VecDeque<Line>,
    history_limit: usize,
    /// How many lines have ever scrolled off the top, evicted ones included. Row `r` of the screen
    /// has the stable line number `scrolled_total + r`, which stays the same as it scrolls away.
    scrolled_total: usize,
}

impl Core {
    fn new(config: TerminalConfig) -> Self {
        let mut c = Core {
            rows: 24,
            cols: 80,
            fitted: None,
            pages: Vec::new(),
            cur_page: 0,
            row: 0,
            col: 0,
            wrap_pending: false,
            attr: Attr::default(),
            protect: false,
            spa: false,
            top: 0,
            bottom: 23,
            left: 0,
            right: MAX_COLS - 1,
            tabs: [false; MAX_COLS],
            modes: Modes::default(),
            inert: BTreeMap::new(),
            g: default_g(true),
            gl: 0,
            gr: 2,
            ss: None,
            saved: None,
            out: Vec::new(),
            record_unhandled: false,
            unhandled: Vec::new(),
            reports_colour: false,
            last_char: None,
            tx_8bit_c1: false,
            answerback: Vec::new(),
            level: 5,
            terminal_id: 10,
            cursor_style: 1,
            bells: 0,
            dcs: Dcs::None,
            vt52_dca: None,
            vt52_graphics: false,
            c1_enabled: true,
            sace_rect: false,
            status_type: 1,
            status_page: Page::new(1),
            parked: None,
            window_title: String::new(),
            icon_name: String::new(),
            fonts: SoftFonts::default(),
            upss: (0, b"%5".to_vec()),
            udk: BTreeMap::new(),
            udk_locked: false,
            pfk: BTreeMap::new(),
            macros: BTreeMap::new(),
            pending: Vec::new(),
            dlda: 2,
            printer_out: Vec::new(),
            printer_ready: None,
            autoprint: false,
            printer_controller: false,
            printer_to_host: false,
            config,
            history: VecDeque::new(),
            history_limit: DEFAULT_SCROLLBACK,
            scrolled_total: 0,
        };
        c.hard_reset();
        c
    }

    // ---- geometry helpers ------------------------------------------------

    fn page(&mut self) -> &mut Page {
        &mut self.pages[self.cur_page]
    }

    fn line_cols(&self, row: usize) -> usize {
        if self.pages[self.cur_page].lines[row].attr.is_double() {
            self.cols / 2
        } else {
            self.cols
        }
    }

    /// Left margin (column), 0 unless DECLRMM is on.
    fn lm(&self) -> usize {
        if self.modes.lrmm { self.left } else { 0 }
    }

    /// Right margin (column) for the cursor line.
    fn rm(&self) -> usize {
        let last = self.line_cols(self.row) - 1;
        if self.modes.lrmm { self.right.min(last) } else { last }
    }

    /// Right margin used for scrolling regions (full-width lines assumed).
    fn region_right(&self) -> usize {
        if self.modes.lrmm { self.right.min(self.cols - 1) } else { self.cols - 1 }
    }

    fn pages_for_rows(rows: usize) -> usize {
        match rows {
            24 => 3,
            25 | 36 => 2,
            _ => 1,
        }
    }

    fn reset_margins(&mut self) {
        self.top = 0;
        self.bottom = self.rows - 1;
        self.left = 0;
        self.right = self.cols - 1;
    }

    fn default_tabs(&mut self) {
        for (i, t) in self.tabs.iter_mut().enumerate() {
            *t = i % 8 == 0 && i != 0;
        }
    }

    fn set_rows(&mut self, rows: usize) {
        self.rows = rows;
        let n = Self::pages_for_rows(rows);
        self.pages.resize_with(n, || Page::new(rows));
        self.pages.truncate(n);
        for p in &mut self.pages {
            p.resize(rows);
        }
        if self.cur_page >= self.pages.len() {
            self.cur_page = 0;
        }
        if self.bottom >= rows {
            self.bottom = rows - 1;
        }
        if self.top >= self.bottom {
            self.top = 0;
        }
        self.row = self.row.min(rows - 1);
    }

    fn clear_all_pages(&mut self) {
        for p in &mut self.pages {
            for l in &mut p.lines {
                *l = Line::blank();
            }
        }
    }

    // ---- resets ----------------------------------------------------------

    fn soft_reset(&mut self) {
        self.exit_status_line();
        // DECAUPSS returns to the Set-Up choice (Table 5-6).
        self.upss = self.config_upss();
        self.modes.tcem = true;
        self.modes.irm = false;
        self.modes.origin = false;
        self.modes.autowrap = false;
        self.modes.nrcm = false;
        self.modes.kam = false;
        self.modes.nkm = false;
        self.modes.ckm = false;
        self.reset_margins();
        self.g = default_g(self.config.default_latin1);
        self.gl = 0;
        self.gr = 2;
        self.ss = None;
        self.attr = Attr::default();
        self.protect = false;
        self.spa = false;
        self.saved = None;
        self.cursor_style = 1;
        self.wrap_pending = false;
        self.vt52_dca = None;
        self.vt52_graphics = false;
    }

    fn hard_reset(&mut self) {
        self.exit_status_line();
        self.status_type = 1;
        self.status_page = Page::new(1);
        self.sace_rect = false;
        self.window_title.clear();
        self.icon_name.clear();
        self.fonts.clear();
        self.upss = self.config_upss();
        self.udk.clear();
        self.udk_locked = false;
        self.pfk.clear();
        self.macros.clear();
        self.pending.clear();
        self.dlda = 2;
        let cfg = self.config.clone();
        self.autoprint = cfg.autoprint;
        self.printer_controller = false;
        self.printer_to_host = false;
        self.modes = Modes {
            kam: false,
            irm: false,
            srm: !cfg.local_echo,
            lnm: cfg.new_line,
            ckm: cfg.app_cursor,
            ansi: !cfg.vt52,
            scnm: cfg.screen_reverse,
            origin: false,
            autowrap: cfg.auto_wrap,
            arm: cfg.autorepeat,
            tcem: cfg.cursor_visible,
            lrmm: false,
            nkm: cfg.app_keypad,
            ncsm: cfg.no_clear_on_column_change,
            nrcm: cfg.nrcs_7bit,
            smooth: cfg.smooth_scroll,
        };
        self.inert = INERT_PRIVATE_MODES.iter().copied().collect();
        self.inert.insert(18, cfg.print_form_feed);
        self.inert.insert(19, cfg.print_full_page);
        for &(m, v) in &cfg.private_modes {
            self.inert.insert(m, v);
        }
        // A hard reset (RIS, or the DECSCL a host sends when it picks its level, as OpenVMS does at login) goes back
        // to the Set-Up size, 80 or 132 by 24. A window that sets the size keeps its own: the Set-Up values date from
        // terminals that had two sizes, and a window that shrank to 80x24 on every login would be of no use.
        let (cols, rows) = self.fitted.unwrap_or((if cfg.columns_132 { 132 } else { 80 }, cfg.lines_per_page));
        self.cols = cols;
        self.cur_page = 0;
        self.pages.clear();
        self.set_rows(rows);
        self.clear_all_pages();
        self.soft_reset();
        // soft_reset restores the fixed Table 5-6 values; a hard reset recalls the saved Set-Up ones.
        self.modes.autowrap = cfg.auto_wrap;
        self.modes.nrcm = cfg.nrcs_7bit;
        self.modes.ckm = cfg.app_cursor;
        self.modes.nkm = cfg.app_keypad;
        self.modes.tcem = cfg.cursor_visible;
        self.cursor_style = cfg.cursor_style;
        self.default_tabs();
        self.row = 0;
        self.col = 0;
        self.level = cfg.level;
        self.terminal_id = cfg.terminal_id;
        self.tx_8bit_c1 = cfg.tx_8bit_c1 && cfg.level > 1;
        self.answerback = cfg.answerback.clone();
        self.status_type = cfg.status_type;
        self.last_char = None;
        self.dcs = Dcs::None;
    }

    fn config_upss(&self) -> (u8, Vec<u8>) {
        if self.config.default_latin1 {
            (0, b"A".to_vec())
        } else {
            (0, b"%5".to_vec())
        }
    }

    /// Apply a new Set-Up configuration: values that changed take effect now.
    fn apply_config(&mut self, new: TerminalConfig) {
        let old = std::mem::replace(&mut self.config, new.clone());
        macro_rules! changed {
            ($f:ident) => {
                old.$f != new.$f
            };
        }
        if changed!(auto_wrap) {
            self.modes.autowrap = new.auto_wrap;
        }
        if changed!(new_line) {
            self.modes.lnm = new.new_line;
        }
        if changed!(screen_reverse) {
            self.modes.scnm = new.screen_reverse;
        }
        if changed!(cursor_visible) {
            self.modes.tcem = new.cursor_visible;
        }
        if changed!(cursor_style) {
            self.cursor_style = new.cursor_style;
        }
        if changed!(smooth_scroll) {
            self.modes.smooth = new.smooth_scroll;
        }
        if changed!(no_clear_on_column_change) {
            self.modes.ncsm = new.no_clear_on_column_change;
        }
        if changed!(nrcs_7bit) {
            self.modes.nrcm = new.nrcs_7bit;
        }
        if changed!(tx_8bit_c1) {
            self.tx_8bit_c1 = new.tx_8bit_c1 && self.level > 1;
        }
        if changed!(terminal_id) {
            self.terminal_id = new.terminal_id;
        }
        if changed!(answerback) {
            self.answerback = new.answerback.clone();
        }
        if changed!(local_echo) {
            self.modes.srm = !new.local_echo;
        }
        if changed!(app_cursor) {
            self.modes.ckm = new.app_cursor;
        }
        if changed!(app_keypad) {
            self.modes.nkm = new.app_keypad;
        }
        if changed!(autorepeat) {
            self.modes.arm = new.autorepeat;
        }
        if changed!(print_full_page) {
            self.inert.insert(19, new.print_full_page);
        }
        if changed!(print_form_feed) {
            self.inert.insert(18, new.print_form_feed);
        }
        if changed!(autoprint) {
            self.autoprint = new.autoprint;
        }
        if changed!(status_type) {
            self.select_status_type(u16::from(new.status_type));
        }
        if changed!(private_modes) {
            for &(m, v) in &new.private_modes {
                self.inert.insert(m, v);
            }
        }
        if changed!(default_latin1) {
            self.upss = self.config_upss();
        }
        if changed!(lines_per_page) {
            self.set_rows(new.lines_per_page);
            self.reset_margins();
        }
        if changed!(columns_132) {
            self.set_columns(if new.columns_132 { 132 } else { 80 });
        }
        if changed!(level) || changed!(vt52) {
            self.level = new.level;
            self.modes.ansi = !new.vt52;
        }
    }

    // ---- output helpers --------------------------------------------------

    fn send(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
    }

    fn csi_intro(&self) -> &'static [u8] {
        if self.tx_8bit_c1 { b"\x9b" } else { b"\x1b[" }
    }

    fn dcs_intro(&self) -> &'static [u8] {
        if self.tx_8bit_c1 { b"\x90" } else { b"\x1bP" }
    }

    fn st(&self) -> &'static [u8] {
        if self.tx_8bit_c1 { b"\x9c" } else { b"\x1b\\" }
    }

    fn send_csi(&mut self, body: &str) {
        let mut v = self.csi_intro().to_vec();
        v.extend_from_slice(body.as_bytes());
        self.out.extend_from_slice(&v);
    }

    // ---- character output ------------------------------------------------

    fn put_char(&mut self, ch: char) {
        if self.wrap_pending {
            self.wrap_pending = false;
            if self.modes.autowrap {
                self.autoprint_line(b'\n');
                self.col = self.lm();
                self.index();
            }
        }
        let row = self.row;
        let last = self.line_cols(row) - 1;
        let rm = if self.col <= self.rm() { self.rm() } else { last };
        self.col = self.col.min(last);
        if self.modes.irm && self.col <= rm {
            self.insert_cells(row, self.col, rm, 1);
        }
        let cell = Cell { ch, attr: self.attr, protected: self.protect, guarded: self.spa };
        let col = self.col;
        self.page().lines[row].cells[col] = cell;
        self.last_char = Some(ch);
        if self.col >= rm {
            self.wrap_pending = self.modes.autowrap;
        } else {
            self.col += 1;
        }
    }

    /// The cell that erasing, inserting, deleting and scrolling leave behind: a space that keeps the
    /// current background colour but none of the other attributes (background-colour erase, as colour
    /// terminals and the hosts written for them expect).
    /// TODO(verify): the programmer manual has no colour, so this follows xterm.
    fn blank_cell(&self) -> Cell {
        Cell { attr: Attr { flags: 0, fg: Color::Default, bg: self.attr.bg }, ..Cell::default() }
    }

    /// Shift cells `col..=right` right by `n`, blanking the vacated cells.
    fn insert_cells(&mut self, row: usize, col: usize, right: usize, n: usize) {
        let n = n.min(right + 1 - col);
        let blank = self.blank_cell();
        let cells = &mut self.page().lines[row].cells;
        for c in (col..=right).rev() {
            cells[c] = if c >= col + n { cells[c - n] } else { blank };
        }
    }

    /// Shift cells `col..=right` left by `n`, blanking the cells at the right.
    fn delete_cells(&mut self, row: usize, col: usize, right: usize, n: usize) {
        let n = n.min(right + 1 - col);
        let blank = self.blank_cell();
        let cells = &mut self.page().lines[row].cells;
        for c in col..=right {
            cells[c] = if c + n <= right { cells[c + n] } else { blank };
        }
    }

    fn glyph_for(&mut self, b: u8) -> char {
        let set = if b >= 0x80 {
            self.g[self.gr]
        } else if let Some(s) = self.ss.take() {
            self.g[s]
        } else {
            self.g[self.gl]
        };
        set.map(b)
    }

    // ---- cursor movement and scrolling ----------------------------------

    fn index(&mut self) {
        if self.parked.is_some() {
            // The status line is a single line: it never scrolls.
            self.wrap_pending = false;
            return;
        }
        if self.row == self.bottom {
            // At the bottom margin the region scrolls, but only when the cursor is inside the
            // left/right margins; outside them the cursor stays put.
            if self.col >= self.lm() && self.col <= self.rm() {
                self.scroll_up_saving(self.top, self.bottom, 1, true);
            }
        } else if self.row + 1 < self.rows {
            self.row += 1;
        }
        self.wrap_pending = false;
    }

    // ---- pages, status line, attribute rectangles --------------------------

    /// NP/PP/PPA/PPB/PPR: move to page `target` (0-based, clamped). `home` selects the home
    /// position, otherwise the cursor keeps its row and column.
    fn goto_page(&mut self, target: isize, home: bool) {
        if self.pages.len() <= 1 || self.parked.is_some() {
            return;
        }
        self.cur_page = target.clamp(0, self.pages.len() as isize - 1) as usize;
        if home {
            self.home();
        }
        self.wrap_pending = false;
    }

    fn enter_status_line(&mut self) {
        if self.parked.is_some() || self.status_type != 2 {
            return;
        }
        let main = MainDisplay {
            pages: std::mem::take(&mut self.pages),
            rows: self.rows,
            cur_page: self.cur_page,
            row: self.row,
            col: self.col,
            top: self.top,
            bottom: self.bottom,
            left: self.left,
            right: self.right,
            wrap_pending: self.wrap_pending,
        };
        self.parked = Some(main);
        self.pages = vec![std::mem::replace(&mut self.status_page, Page::new(1))];
        self.rows = 1;
        self.cur_page = 0;
        self.row = 0;
        self.col = 0;
        self.top = 0;
        self.bottom = 0;
        self.wrap_pending = false;
    }

    fn exit_status_line(&mut self) {
        if let Some(m) = self.parked.take() {
            if let Some(pg) = self.pages.pop() {
                self.status_page = pg;
            }
            self.pages = m.pages;
            self.rows = m.rows;
            self.cur_page = m.cur_page;
            self.row = m.row;
            self.col = m.col;
            self.top = m.top;
            self.bottom = m.bottom;
            self.left = m.left;
            self.right = m.right;
            self.wrap_pending = m.wrap_pending;
        }
    }

    /// DECSSDT.
    fn select_status_type(&mut self, ps: u16) {
        if ps > 2 {
            return;
        }
        self.exit_status_line();
        let ps = ps as u8;
        if ps == 2 && self.status_type != 2 {
            // Changing from indicator to host-writable gives an empty line.
            self.status_page = Page::new(1);
        }
        self.status_type = ps;
    }

    /// DECCARA (`reverse == false`) and DECRARA (`reverse == true`).
    fn change_attrs_rect(&mut self, p: &Params, reverse: bool) {
        let Some((t, l, b, r)) = self.rect_opts(p, 0, !self.sace_rect) else { return };
        let mut set = 0u8;
        let mut clear = 0u8;
        let mut toggle = 0u8;
        let all = Attr::BOLD | Attr::UNDERLINE | Attr::BLINK | Attr::REVERSE;
        let list: Vec<u16> = if p.len() <= 4 { vec![0] } else { p.iter().skip(4).map(|v| v.unwrap_or(0)).collect() };
        for v in list {
            let bit = match v {
                1 => Attr::BOLD,
                4 => Attr::UNDERLINE,
                5 => Attr::BLINK,
                7 => Attr::REVERSE,
                _ => 0,
            };
            if reverse {
                if v == 0 {
                    toggle ^= all;
                } else {
                    toggle ^= bit;
                }
            } else {
                match v {
                    0 => {
                        set = 0;
                        clear = all;
                    }
                    1 | 4 | 5 | 7 => {
                        set |= bit;
                        clear &= !bit;
                    }
                    22 => {
                        clear |= Attr::BOLD;
                        set &= !Attr::BOLD;
                    }
                    24 => {
                        clear |= Attr::UNDERLINE;
                        set &= !Attr::UNDERLINE;
                    }
                    25 => {
                        clear |= Attr::BLINK;
                        set &= !Attr::BLINK;
                    }
                    27 => {
                        clear |= Attr::REVERSE;
                        set &= !Attr::REVERSE;
                    }
                    _ => {}
                }
            }
        }
        let stream = !self.sace_rect;
        for row in t..=b {
            let (c0, c1) = if stream {
                let first = if row == t { l } else { 0 };
                let last = if row == b { r } else { self.cols - 1 };
                (first, last)
            } else {
                (l, r)
            };
            for c in c0..=c1 {
                let a = &mut self.pages[self.cur_page].lines[row].cells[c].attr.flags;
                *a = ((*a & !clear) | set) ^ toggle;
            }
        }
    }

    fn reverse_index(&mut self) {
        if self.row == self.top {
            if self.col >= self.lm() && self.col <= self.rm() {
                self.scroll_down(self.top, self.bottom, 1);
            }
        } else if self.row > 0 {
            self.row -= 1;
        }
        self.wrap_pending = false;
    }

    fn full_width(&self) -> bool {
        self.lm() == 0 && self.region_right() == self.cols - 1
    }

    /// Scroll lines `top..=bottom` up by `n` within the left/right margins.
    fn scroll_up(&mut self, top: usize, bottom: usize, n: usize) {
        self.scroll_up_saving(top, bottom, n, false);
    }

    /// As `scroll_up`. With `save`, lines pushed off the top of a whole-screen scroll of the first
    /// page go into the scroll-back (a line feed at the bottom, not an insert or delete line).
    fn scroll_up_saving(&mut self, top: usize, bottom: usize, n: usize, save: bool) {
        let n = n.min(bottom + 1 - top);
        if n == 0 {
            return;
        }
        if self.full_width() {
            let save = save && top == 0 && bottom + 1 == self.rows && self.cur_page == 0 && self.parked.is_none();
            let mut gone = Vec::new();
            let bg = self.attr.bg;
            let lines = &mut self.page().lines;
            if save {
                for l in &mut lines[..n] {
                    gone.push(std::mem::replace(l, Line::blank_with(bg)));
                }
            }
            lines[top..=bottom].rotate_left(n);
            for l in &mut lines[bottom + 1 - n..=bottom] {
                *l = Line::blank_with(bg);
            }
            for l in gone {
                self.push_history(l);
            }
        } else {
            let (l, r) = (self.lm(), self.region_right());
            let blank = self.blank_cell();
            let lines = &mut self.page().lines;
            for row in top..=bottom {
                for c in l..=r {
                    lines[row].cells[c] = if row + n <= bottom { lines[row + n].cells[c] } else { blank };
                }
            }
        }
    }

    /// Keep a line that has left the top of the screen, if scroll-back is on.
    fn push_history(&mut self, mut line: Line) {
        self.scrolled_total += 1;
        if self.history_limit == 0 {
            return;
        }
        let keep = line.cells.iter().rposition(|c| *c != Cell::default()).map_or(0, |i| i + 1);
        line.cells.truncate(keep);
        line.cells.shrink_to_fit();
        self.history.push_back(line);
        while self.history.len() > self.history_limit {
            self.history.pop_front();
        }
    }

    /// Move the lines of the main display down to its last used one into the scroll-back, so that
    /// what was on the screen can still be read after it is cleared for a new connection.
    fn archive_screen(&mut self) {
        self.exit_status_line();
        let Some(page) = self.pages.first() else { return };
        let used = page.lines.iter().rposition(|l| l.attr != LineAttr::Single || l.cells.iter().any(|c| *c != Cell::default()));
        let lines: Vec<Line> = used.map_or_else(Vec::new, |last| page.lines[..=last].to_vec());
        for l in lines {
            self.push_history(l);
        }
    }

    fn scroll_down(&mut self, top: usize, bottom: usize, n: usize) {
        let n = n.min(bottom + 1 - top);
        if n == 0 {
            return;
        }
        if self.full_width() {
            let bg = self.attr.bg;
            let lines = &mut self.page().lines;
            lines[top..=bottom].rotate_right(n);
            for l in &mut lines[top..top + n] {
                *l = Line::blank_with(bg);
            }
        } else {
            let (l, r) = (self.lm(), self.region_right());
            let blank = self.blank_cell();
            let lines = &mut self.page().lines;
            for row in (top..=bottom).rev() {
                for c in l..=r {
                    lines[row].cells[c] = if row >= top + n { lines[row - n].cells[c] } else { blank };
                }
            }
        }
    }

    fn carriage_return(&mut self) {
        self.col = if self.col >= self.lm() { self.lm() } else { 0 };
        self.wrap_pending = false;
    }

    fn line_feed(&mut self) {
        self.index();
        if self.modes.lnm {
            self.carriage_return();
        }
    }

    fn backspace(&mut self) {
        let limit = if self.col >= self.lm() { self.lm() } else { 0 };
        if self.col > limit {
            self.col -= 1;
        }
        self.wrap_pending = false;
    }

    fn horizontal_tab(&mut self) {
        let last = self.line_cols(self.row) - 1;
        let limit = if self.col <= self.rm() { self.rm() } else { last };
        let mut c = self.col;
        while c < limit {
            c += 1;
            if self.tabs[c] {
                break;
            }
        }
        self.col = c.min(limit);
        self.wrap_pending = false;
    }

    fn back_tab(&mut self, n: usize) {
        for _ in 0..n {
            let mut c = self.col;
            while c > 0 {
                c -= 1;
                if self.tabs[c] {
                    break;
                }
            }
            self.col = c;
        }
        self.wrap_pending = false;
    }

    fn move_to(&mut self, row: usize, col: usize) {
        // Absolute addressing, honouring origin mode.
        let (r0, r1, c0, c1) = if self.modes.origin {
            (self.top, self.bottom, self.lm(), self.region_right())
        } else {
            (0, self.rows - 1, 0, self.cols - 1)
        };
        self.row = (r0 + row).min(r1);
        let c1 = c1.min(self.line_cols(self.row) - 1);
        self.col = (c0 + col).min(c1);
        self.wrap_pending = false;
    }

    fn home(&mut self) {
        self.move_to(0, 0);
    }

    fn cursor_up(&mut self, n: usize) {
        let limit = if self.row >= self.top { self.top } else { 0 };
        self.row = self.row.saturating_sub(n).max(limit);
        self.wrap_pending = false;
    }

    fn cursor_down(&mut self, n: usize) {
        let limit = if self.row <= self.bottom { self.bottom } else { self.rows - 1 };
        self.row = (self.row + n).min(limit);
        self.wrap_pending = false;
    }

    fn cursor_forward(&mut self, n: usize) {
        let last = self.line_cols(self.row) - 1;
        let limit = if self.col <= self.rm() { self.rm() } else { last };
        self.col = (self.col + n).min(limit);
        self.wrap_pending = false;
    }

    fn cursor_back(&mut self, n: usize) {
        let limit = if self.col >= self.lm() { self.lm() } else { 0 };
        self.col = self.col.saturating_sub(n).max(limit);
        self.wrap_pending = false;
    }

    // ---- erasing ---------------------------------------------------------

    fn erase_cells(&mut self, row: usize, c0: usize, c1: usize, mode: Erase) {
        let blank = self.blank_cell();
        let cells = &mut self.page().lines[row].cells;
        for c in c0..=c1.min(MAX_COLS - 1) {
            match mode {
                // DECSED/DECSEL/DECSERA: skip DECSCA-protected cells, keep attributes.
                Erase::Selective => {
                    if !cells[c].protected {
                        cells[c].ch = ' ';
                    }
                }
                // ED/EL/ECH: skip ISO guarded cells; DECSCA protection does not matter.
                Erase::Normal => {
                    if !cells[c].guarded {
                        cells[c] = blank;
                    }
                }
                Erase::Force => cells[c] = blank,
                // Rectangular erase leaves the colours alone, as DECALN and DECSERA do.
                Erase::Rect => cells[c] = Cell::default(),
            }
        }
    }

    fn erase_line_to_single(&mut self, row: usize) {
        self.page().lines[row].attr = LineAttr::Single;
    }

    fn erase_in_line(&mut self, mode: u16, selective: bool) {
        let em = if selective { Erase::Selective } else { Erase::Normal };
        let row = self.row;
        let last = MAX_COLS - 1;
        match mode {
            0 => self.erase_cells(row, self.col, last, em),
            1 => self.erase_cells(row, 0, self.col, em),
            2 => {
                self.erase_cells(row, 0, last, em);
                if !selective {
                    self.erase_line_to_single(row);
                }
            }
            _ => return,
        }
        self.wrap_pending = false;
    }

    fn erase_in_display(&mut self, mode: u16, selective: bool) {
        let em = if selective { Erase::Selective } else { Erase::Normal };
        let last = MAX_COLS - 1;
        match mode {
            0 => {
                self.erase_cells(self.row, self.col, last, em);
                for r in self.row + 1..self.rows {
                    self.erase_cells(r, 0, last, em);
                    if !selective {
                        self.erase_line_to_single(r);
                    }
                }
            }
            1 => {
                for r in 0..self.row {
                    self.erase_cells(r, 0, last, em);
                    if !selective {
                        self.erase_line_to_single(r);
                    }
                }
                self.erase_cells(self.row, 0, self.col, em);
            }
            2 => {
                // The manual: ED 2 erases the complete display, so it also clears guarded cells.
                let em = if selective { Erase::Selective } else { Erase::Force };
                for r in 0..self.rows {
                    self.erase_cells(r, 0, last, em);
                    if !selective {
                        self.erase_line_to_single(r);
                    }
                }
            }
            _ => return,
        }
        self.wrap_pending = false;
    }

    // ---- rectangular operations -----------------------------------------

    /// Parse `Pt;Pl;Pb;Pr` starting at parameter `i`. Returns 0-based inclusive bounds.
    fn rect(&self, p: &Params, i: usize) -> Option<(usize, usize, usize, usize)> {
        self.rect_opts(p, i, false)
    }

    /// As `rect`; with `stream` the left column may exceed the right (a DECCARA/DECRARA stream).
    fn rect_opts(&self, p: &Params, i: usize, stream: bool) -> Option<(usize, usize, usize, usize)> {
        let (r0, c0) = if self.modes.origin { (self.top, self.lm()) } else { (0, 0) };
        let t = r0 + usize::from(p.num(i, 1)) - 1;
        let l = c0 + usize::from(p.num(i + 1, 1)) - 1;
        let b = match p.raw(i + 2) {
            None | Some(0) => self.rows - 1,
            Some(v) => (r0 + usize::from(v) - 1).min(self.rows - 1),
        };
        let r = match p.raw(i + 3) {
            None | Some(0) => self.cols - 1,
            Some(v) => (c0 + usize::from(v) - 1).min(self.cols - 1),
        };
        if t > b || (l > r && !stream) || t >= self.rows || l >= self.cols {
            return None;
        }
        Some((t, l, b, r))
    }

    fn fill_rect(&mut self, p: &Params) {
        let code = p.get0(0);
        if !(32..=126).contains(&code) && !(160..=255).contains(&code) {
            return;
        }
        let Some((t, l, b, r)) = self.rect(p, 1) else { return };
        let ch = self.glyph_for(code as u8);
        let cell = Cell { ch, attr: self.attr, protected: self.protect, guarded: self.spa };
        for row in t..=b {
            for c in l..=r {
                self.page().lines[row].cells[c] = cell;
            }
        }
    }

    fn erase_rect(&mut self, p: &Params, selective: bool) {
        let Some((t, l, b, r)) = self.rect(p, 0) else { return };
        for row in t..=b {
            self.erase_cells(row, l, r, if selective { Erase::Selective } else { Erase::Rect });
        }
    }

    fn copy_rect(&mut self, p: &Params) {
        // Pts;Pls;Pbs;Prs;Pps;Ptd;Pld;Ppd
        let Some((t, l, b, r)) = self.rect(p, 0) else { return };
        let src_page = usize::from(p.num(4, 1)) - 1;
        let dst_page = usize::from(p.num(7, 1)) - 1;
        if src_page >= self.pages.len() || dst_page >= self.pages.len() {
            return;
        }
        let (r0, c0) = if self.modes.origin { (self.top, self.lm()) } else { (0, 0) };
        let dt = r0 + usize::from(p.num(5, 1)) - 1;
        let dl = c0 + usize::from(p.num(6, 1)) - 1;
        if dt >= self.rows || dl >= self.cols {
            return;
        }
        let h = (b - t + 1).min(self.rows - dt);
        let w = (r - l + 1).min(self.cols - dl);
        let mut buf = Vec::with_capacity(h * w);
        for row in 0..h {
            for c in 0..w {
                buf.push(self.pages[src_page].lines[t + row].cells[l + c]);
            }
        }
        for row in 0..h {
            for c in 0..w {
                self.pages[dst_page].lines[dt + row].cells[dl + c] = buf[row * w + c];
            }
        }
    }

    /// DECRQCRA: `CSI Pid ; Pp ; Pt ; Pl ; Pb ; Pr * y` answered with `DCS Pid ! ~ xxxx ST`.
    ///
    /// TODO(verify): the manual defines the report format but not the algorithm. This is the
    /// DEC convention esctest assumes: the 16-bit two's complement of the sum of character codes.
    fn checksum_report(&mut self, p: &Params) {
        let pid = p.get0(0);
        let page = usize::from(p.get0(1));
        let mut sum: u32 = 0;
        if page == 0 {
            for pg in &self.pages {
                for l in &pg.lines {
                    for c in &l.cells[..self.cols] {
                        sum = sum.wrapping_add(cell_code(c.ch));
                    }
                }
            }
        } else {
            let Some((t, l, b, r)) = self.rect(p, 2) else { return };
            let pg = &self.pages[(page - 1).min(self.pages.len() - 1)];
            for row in t..=b {
                for c in l..=r {
                    sum = sum.wrapping_add(cell_code(pg.lines[row].cells[c].ch));
                }
            }
        }
        let checksum = (0u32.wrapping_sub(sum) & 0xFFFF) as u16;
        let mut v = self.dcs_intro().to_vec();
        v.extend_from_slice(format!("{pid}!~{checksum:04X}").as_bytes());
        v.extend_from_slice(self.st());
        self.out.extend_from_slice(&v);
    }

    // ---- inserting / deleting --------------------------------------------

    fn in_margins(&self) -> bool {
        self.row >= self.top && self.row <= self.bottom && self.col >= self.lm() && self.col <= self.rm()
    }

    fn insert_lines(&mut self, n: usize) {
        if !self.in_margins() {
            return;
        }
        self.scroll_down(self.row, self.bottom, n);
        self.col = self.lm();
        self.wrap_pending = false;
    }

    fn delete_lines(&mut self, n: usize) {
        if !self.in_margins() {
            return;
        }
        self.scroll_up(self.row, self.bottom, n);
        self.col = self.lm();
        self.wrap_pending = false;
    }

    fn insert_columns(&mut self, col: usize, n: usize) {
        let right = self.region_right();
        for row in self.top..=self.bottom {
            self.insert_cells(row, col, right, n);
        }
    }

    fn delete_columns(&mut self, col: usize, n: usize) {
        let right = self.region_right();
        for row in self.top..=self.bottom {
            self.delete_cells(row, col, right, n);
        }
    }

    // ---- save / restore --------------------------------------------------

    fn save_cursor(&mut self) {
        self.saved = Some(SavedCursor {
            row: self.row,
            col: self.col,
            attr: self.attr,
            protect: self.protect,
            origin: self.modes.origin,
            wrap_pending: self.wrap_pending,
            autowrap: self.modes.autowrap,
            g: self.g,
            gl: self.gl,
            gr: self.gr,
            ss: self.ss,
        });
    }

    fn restore_cursor(&mut self) {
        match self.saved.clone() {
            Some(s) => {
                self.modes.origin = s.origin;
                self.row = s.row.min(self.rows - 1);
                self.col = s.col.min(self.cols - 1);
                self.attr = s.attr;
                self.protect = s.protect;
                self.modes.autowrap = s.autowrap;
                self.wrap_pending = s.wrap_pending && s.autowrap;
                self.g = s.g;
                self.gl = s.gl;
                self.gr = s.gr;
                self.ss = s.ss;
            }
            None => {
                // Nothing saved: home position, default attributes (manual, DECSTR table).
                self.modes.origin = false;
                self.home();
                self.attr = Attr::default();
                self.protect = false;
                self.g = default_g(self.config.default_latin1);
                self.gl = 0;
                self.gr = 2;
            }
        }
    }

    // ---- modes -----------------------------------------------------------

    /// Resize the display to fit a window (not something the real VT520 could do; host-driven
    /// 80/132 switching and `set_config` still behave as on the terminal). Contents are kept, newly
    /// exposed columns are blank, margins reset and the cursor is clamped onto the screen.
    pub fn resize_window(&mut self, cols: usize, rows: usize) {
        let cols = cols.clamp(MIN_WINDOW_COLS, MAX_COLS);
        let rows = rows.clamp(MIN_WINDOW_ROWS, MAX_WINDOW_ROWS);
        self.fitted = Some((cols, rows));
        if cols == self.cols && rows == self.rows {
            return;
        }
        let old = self.cols;
        if cols > old {
            for p in &mut self.pages {
                for l in &mut p.lines {
                    for c in &mut l.cells[old..cols] {
                        *c = Cell::default();
                    }
                }
            }
            for i in old..cols {
                self.tabs[i] = i % 8 == 0;
            }
        }
        self.cols = cols;
        // Fewer rows than the cursor needs: the top lines go to the scroll-back, not the bottom ones.
        if rows < self.rows && self.row >= rows && self.parked.is_none() && self.cur_page == 0 {
            let shift = self.row + 1 - rows;
            let gone: Vec<Line> = self.pages[0].lines.drain(..shift).collect();
            self.pages[0].lines.extend((0..shift).map(|_| Line::blank()));
            for l in gone {
                self.push_history(l);
            }
            self.row -= shift;
        }
        self.set_rows(rows);
        self.reset_margins();
        self.col = self.col.min(cols - 1);
        self.row = self.row.min(rows - 1);
        self.wrap_pending = false;
    }

    fn set_columns(&mut self, cols: usize) {
        self.cols = cols;
        if !self.modes.ncsm {
            self.clear_all_pages();
        } else if cols == 80 {
            // Going to 80 columns always clears columns 81-132 (manual, Set-Up 2.8.4).
            for p in &mut self.pages {
                for l in &mut p.lines {
                    for c in &mut l.cells[80..] {
                        *c = Cell::default();
                    }
                }
            }
        }
        self.reset_margins();
        self.modes.origin = false;
        self.home();
    }

    fn set_ansi_mode(&mut self, n: u16, on: bool) {
        match n {
            2 => self.modes.kam = on,
            4 => self.modes.irm = on,
            12 => self.modes.srm = on,
            20 => self.modes.lnm = on,
            _ => {}
        }
    }

    fn set_private_mode(&mut self, n: u16, on: bool) {
        match n {
            1 => self.modes.ckm = on,
            2 => {
                self.modes.ansi = on;
                if !on {
                    self.vt52_graphics = false;
                }
            }
            3 => self.set_columns(if on { 132 } else { 80 }),
            4 => self.modes.smooth = on,
            5 => self.modes.scnm = on,
            6 => {
                self.modes.origin = on;
                self.home();
            }
            7 => {
                self.modes.autowrap = on;
                if !on {
                    self.wrap_pending = false;
                }
            }
            8 => self.modes.arm = on,
            25 => self.modes.tcem = on,
            42 => self.modes.nrcm = on,
            66 if self.level >= 2 => self.modes.nkm = on,
            69 if self.level >= 4 => {
                self.modes.lrmm = on;
                if on {
                    // Manual (DECLRMM): all line attributes become single width/height.
                    for p in &mut self.pages {
                        for l in &mut p.lines {
                            l.attr = LineAttr::Single;
                        }
                    }
                } else {
                    self.left = 0;
                    self.right = self.cols - 1;
                }
            }
            95 if self.level >= 5 => self.modes.ncsm = on,
            69 | 95 => {}
            // DECHCCM is always reset and cannot be changed (Table 5-3, footnote).
            60 => {}
            n => {
                if let Some(v) = self.inert.get_mut(&n) {
                    *v = on;
                }
            }
        }
    }

    /// DECRPM value: 0 unrecognised, 1 set, 2 reset, 3 permanently set, 4 permanently reset.
    fn ansi_mode_state(&self, n: u16) -> u8 {
        let bool_state = |b: bool| if b { 1 } else { 2 };
        match n {
            2 => bool_state(self.modes.kam),
            3 => 2, // CRM: follows Set-Up; reset by default. TODO(verify)
            4 => bool_state(self.modes.irm),
            12 => bool_state(self.modes.srm),
            20 => bool_state(self.modes.lnm),
            1 | 5 | 7 | 10 | 11 | 13..=19 => 4,
            _ => 0,
        }
    }

    fn private_mode_state(&self, n: u16) -> u8 {
        let bool_state = |b: bool| if b { 1 } else { 2 };
        match n {
            1 => bool_state(self.modes.ckm),
            2 => bool_state(self.modes.ansi),
            3 => bool_state(self.cols == 132),
            4 => bool_state(self.modes.smooth),
            5 => bool_state(self.modes.scnm),
            6 => bool_state(self.modes.origin),
            7 => bool_state(self.modes.autowrap),
            8 => bool_state(self.modes.arm),
            25 => bool_state(self.modes.tcem),
            42 => bool_state(self.modes.nrcm),
            66 => bool_state(self.modes.nkm),
            69 if self.level >= 4 => bool_state(self.modes.lrmm),
            95 if self.level >= 5 => bool_state(self.modes.ncsm),
            69 | 95 => 0,
            // DECHCCM: the manual marks it "always reset ... cannot be changed", which DECRPM reports as 4.
            60 => 4,
            n => self.inert.get(&n).map_or(0, |&v| bool_state(v)),
        }
    }

    // ---- reports ---------------------------------------------------------

    fn primary_da(&mut self) {
        // VT100 mode never claims to be more than a VT102, whatever ID was chosen before the level changed.
        let id = if self.level == 1 { self.terminal_id.min(2) } else { self.terminal_id };
        let body = match id {
            0 => "?1;2c",
            1 => "?1;0c",
            2 => "?6c",
            5 => "?62;1;2;7;8c",
            7 => "?63;1;2;7;8c",
            9 => "?64;1;2;7;8;9;15;18;21c",
            _ if self.reports_colour => "?65;1;2;7;9;12;18;19;21;22;23;24;42;44;45;46c",
            _ => "?65;1;2;7;9;12;18;19;21;23;24;42;44;45;46c",
        };
        self.send_csi(body);
    }

    fn cursor_report_pos(&self) -> (usize, usize) {
        if self.modes.origin {
            (self.row - self.top + 1, self.col - self.lm() + 1)
        } else {
            (self.row + 1, self.col + 1)
        }
    }

    fn report_mode(&mut self, private: bool, n: u16) {
        let state = if private { self.private_mode_state(n) } else { self.ansi_mode_state(n) };
        let q = if private { "?" } else { "" };
        self.send_csi(&format!("{q}{n};{state}$y"));
    }

    fn sgr_string(&self) -> String {
        let mut s = String::from("0");
        for (flag, code) in [
            (Attr::BOLD, "1"),
            (Attr::UNDERLINE, "4"),
            (Attr::BLINK, "5"),
            (Attr::REVERSE, "7"),
            (Attr::INVISIBLE, "8"),
        ] {
            if self.attr.has(flag) {
                s.push(';');
                s.push_str(code);
            }
        }
        for (color, base, bright, extended) in [(self.attr.fg, 30, 90, 38), (self.attr.bg, 40, 100, 48)] {
            match color {
                Color::Default => {}
                Color::Indexed(n) if n < 8 => s.push_str(&format!(";{}", base + u16::from(n))),
                Color::Indexed(n) if n < 16 => s.push_str(&format!(";{}", bright + u16::from(n) - 8)),
                Color::Indexed(n) => s.push_str(&format!(";{extended};5;{n}")),
                Color::Rgb(r, g, b) => s.push_str(&format!(";{extended};2;{r};{g};{b}")),
            }
        }
        s
    }

    fn rqss(&mut self, req: &[u8]) {
        let body = match req {
            b"m" => Some(format!("{}m", self.sgr_string())),
            b"r" => Some(format!("{};{}r", self.top + 1, self.bottom + 1)),
            b"s" => Some(format!("{};{}s", self.left + 1, self.right.min(self.cols - 1) + 1)),
            b"\"q" => Some(format!("{}\"q", u8::from(self.protect))),
            b" q" => Some(format!("{} q", self.cursor_style)),
            b"\"p" => Some(format!("{};{}\"p", 60 + u16::from(self.level), u8::from(!self.tx_8bit_c1))),
            b"t" => Some(format!("{}t", self.rows)),
            b"$|" => Some(format!("{}$|", self.cols)),
            b"*|" => Some(format!("{}*|", self.rows)),
            b"$}" => Some(format!("{}$}}", u8::from(self.parked.is_some()))),
            b"$~" => Some(format!("{}$~", self.status_type)),
            b"*x" => Some(format!("{}*x", if self.sace_rect { 2 } else { 0 })),
            b",z" => Some(format!("{},z", self.dlda)),
            _ => None,
        };
        let mut v = self.dcs_intro().to_vec();
        match body {
            Some(b) => {
                v.extend_from_slice(b"1$r");
                v.extend_from_slice(b.as_bytes());
            }
            None => v.extend_from_slice(b"0$r"),
        }
        v.extend_from_slice(self.st());
        self.out.extend_from_slice(&v);
    }

    // ---- SGR -------------------------------------------------------------

    fn sgr(&mut self, p: &Params) {
        if p.is_empty() {
            self.attr = Attr::default();
            return;
        }
        let mut i = 0;
        while i < p.len() {
            let v = p.raw(i).unwrap_or(0);
            // Colon sub-parameters that belong to this code (`4:3`, `38:2::r:g:b`).
            let mut end = i + 1;
            while end < p.len() && p.is_sub(end) {
                end += 1;
            }
            match v {
                0 => self.attr = Attr::default(),
                1 => self.attr.set(Attr::BOLD, true),
                // `4:0` is underline off and `4:n` a style of underline; only the plain one is drawn.
                4 => self.attr.set(Attr::UNDERLINE, !(end > i + 1 && p.get0(i + 1) == 0)),
                5 => self.attr.set(Attr::BLINK, true),
                7 => self.attr.set(Attr::REVERSE, true),
                8 => self.attr.set(Attr::INVISIBLE, true),
                // The "off" codes are level 2 and up (SGR table: VT100 mode has only 0, 1, 4, 5 and 7).
                22 if self.level >= 2 => self.attr.set(Attr::BOLD, false),
                24 if self.level >= 2 => self.attr.set(Attr::UNDERLINE, false),
                25 if self.level >= 2 => self.attr.set(Attr::BLINK, false),
                27 if self.level >= 2 => self.attr.set(Attr::REVERSE, false),
                28 => self.attr.set(Attr::INVISIBLE, false),
                30..=37 => self.attr.fg = Color::Indexed((v - 30) as u8),
                39 => self.attr.fg = Color::Default,
                40..=47 => self.attr.bg = Color::Indexed((v - 40) as u8),
                49 => self.attr.bg = Color::Default,
                90..=97 => self.attr.fg = Color::Indexed((v - 90) as u8 + 8),
                100..=107 => self.attr.bg = Color::Indexed((v - 100) as u8 + 8),
                // 38 and 48 set the foreground and background, 58 an underline colour that is not drawn
                // but must still be skipped, or its `5` would read as "blink".
                38 | 48 | 58 => match Self::extended_color(p, i, end) {
                    // A malformed or truncated colour ends the sequence, as in xterm.
                    None => return,
                    Some((color, next)) => {
                        match v {
                            38 => self.attr.fg = color,
                            48 => self.attr.bg = color,
                            _ => {}
                        }
                        i = next;
                        continue;
                    }
                },
                _ => {}
            }
            i = end;
        }
    }

    /// The colour introduced by SGR 38, 48 or 58 at parameter `i`, and the index of the next parameter.
    /// `end` is the end of `i`'s colon sub-parameters. Both `38;5;n` and `38:5:n` (and the true-colour
    /// forms `38;2;r;g;b`, `38:2:r:g:b` and `38:2::r:g:b` with an empty colour-space slot) are read.
    /// `None` means the colour is truncated or invalid.
    fn extended_color(p: &Params, i: usize, end: usize) -> Option<(Color, usize)> {
        let byte = |v: u16| u8::try_from(v).ok();
        if end > i + 1 {
            // Colon form: everything is inside this parameter's sub-parameters.
            let sub: Vec<u16> = (i + 1..end).map(|k| p.get0(k)).collect();
            let color = match sub.as_slice() {
                [5, n] => Color::Indexed(byte(*n)?),
                [2, r, g, b] | [2, _, r, g, b] => Color::Rgb(byte(*r)?, byte(*g)?, byte(*b)?),
                _ => return None,
            };
            return Some((color, end));
        }
        match p.get0(i + 1) {
            5 if i + 2 < p.len() => Some((Color::Indexed(byte(p.get0(i + 2))?), i + 3)),
            2 if i + 4 < p.len() => {
                Some((Color::Rgb(byte(p.get0(i + 2))?, byte(p.get0(i + 3))?, byte(p.get0(i + 4))?), i + 5))
            }
            _ => None,
        }
    }

    // ---- ESC dispatch ----------------------------------------------------

    /// Resolve a designator (`dscs` = remaining intermediates then final) to a character set.
    fn charset_lookup(&mut self, is96: bool, dscs: &[u8]) -> Option<Charset> {
        if self.fonts.has(dscs, is96) {
            return self.fonts.name_index(dscs).map(Charset::Drcs);
        }
        if dscs == b"<" {
            let (pn, name) = self.upss.clone();
            let _ = pn;
            let set = self.charset_lookup(is96 || name.as_slice() != b"%5", &name)?;
            return Some(set);
        }
        let n = |x| Some(Charset::Nrcs(x));
        if is96 {
            return match dscs {
                b"A" => Some(Charset::Latin1),
                b"B" => Some(Charset::Latin2),
                b"F" => Some(Charset::IsoGreek),
                b"H" => Some(Charset::IsoHebrew),
                b"L" => Some(Charset::LatinCyrillic),
                b"M" => Some(Charset::Latin5),
                _ => None,
            };
        }
        match dscs {
            b"B" => Some(Charset::Ascii),
            b"0" => Some(Charset::DecSpecial),
            b"A" => Some(Charset::Uk),
            b"%5" => Some(Charset::DecSupplemental),
            b">" => Some(Charset::DecTechnical),
            b"5" | b"C" => n(Nrc::Finnish),
            b"R" => n(Nrc::French),
            b"9" | b"Q" => n(Nrc::FrenchCanadian),
            b"K" => n(Nrc::German),
            b"Y" => n(Nrc::Italian),
            b"`" | b"E" | b"6" => n(Nrc::NorwegianDanish),
            b"%6" => n(Nrc::Portuguese),
            b"Z" => n(Nrc::Spanish),
            b"7" | b"H" => n(Nrc::Swedish),
            b"=" => n(Nrc::Swiss),
            b"%=" => n(Nrc::Hebrew),
            // TODO: DEC Greek ("?), Hebrew ("4), Turkish (%0), Cyrillic (&4) and the Turkish (%2),
            // Greek (">), Russian (&5) and SCS (%3) NRCS: the manual gives their tables only as figures.
            _ => None,
        }
    }

    fn designate(&mut self, slot: usize, inter: &[u8], fin: u8) {
        let is96 = matches!(inter.first(), Some(b'-' | b'.' | b'/'));
        let mut dscs = inter[1..].to_vec();
        dscs.push(fin);
        if let Some(set) = self.charset_lookup(is96, &dscs) {
            // VT100 mode has G0 and G1 only, and only ASCII, the national sets and DEC Special
            // Graphics (no supplemental, Technical or soft sets; VT420 manual, Table 5-1).
            if self.level == 1 && (slot > 1 || !matches!(set, Charset::Ascii | Charset::DecSpecial | Charset::Uk | Charset::Nrcs(_))) {
                return;
            }
            // 96-character sets exist only in G1-G3.
            if !(set.is_96() && slot == 0) {
                self.g[slot] = set;
            }
        }
    }

    /// The designator (Dscs) of a character set, as used in reports.
    fn designator(&self, set: Charset) -> Vec<u8> {
        let v: &[u8] = match set {
            Charset::Ascii => b"B",
            Charset::DecSpecial => b"0",
            Charset::DecSupplemental => b"%5",
            Charset::DecTechnical => b">",
            Charset::Latin1 | Charset::Uk => b"A",
            Charset::Latin2 => b"B",
            Charset::Latin5 => b"M",
            Charset::LatinCyrillic => b"L",
            Charset::IsoGreek => b"F",
            Charset::IsoHebrew => b"H",
            Charset::Nrcs(n) => match n {
                Nrc::Finnish => b"5",
                Nrc::French => b"R",
                Nrc::FrenchCanadian => b"9",
                Nrc::German => b"K",
                Nrc::Italian => b"Y",
                Nrc::NorwegianDanish => b"E",
                Nrc::Portuguese => b"%6",
                Nrc::Spanish => b"Z",
                Nrc::Swedish => b"7",
                Nrc::Swiss => b"=",
                Nrc::Hebrew => b"%=",
            },
            Charset::Drcs(i) => return self.fonts.names.get(usize::from(i)).cloned().unwrap_or_else(|| b"B".to_vec()),
        };
        v.to_vec()
    }

    // ---- control strings: DECDLD, DECUDK, DECPFK, DECDMAC, DECAUPSS, DECRSPS --

    fn finish_dcs(&mut self, kind: DcsKind, p: [u16; 8], buf: Vec<u8>) {
        match kind {
            DcsKind::Dld => {
                let pfn = p[0];
                let (pcmw, pss, pu, pcmh, pcss) = (p[3], p[4], p[5], p[6], p[7]);
                // Illegal values make the terminal ignore the whole sequence (manual, Table 5-2).
                if pfn > 2 || p[1] > 95 || p[2] > 2 || pcmw > 10 || pcmh > 16 || pcss > 1 {
                    return;
                }
                if !matches!(pss, 0 | 1 | 2 | 11 | 12 | 21 | 22) {
                    return;
                }
                let wide = pss == 2 || pss == 12 || pss == 22;
                let width = match pcmw {
                    0 => if wide { 6 } else { 10 },
                    1 => return,
                    2..=4 => (pcmw + 3) as u8,
                    w => w as u8,
                };
                let height = if pcmh == 0 || (2..=4).contains(&pcmw) { 16 } else { pcmh as u8 };
                self.fonts.load(
                    LoadParams {
                        font_no: pfn as u8,
                        start: p[1] as u8,
                        erase: p[2] as u8,
                        cell_width: width,
                        pss: pss as u8,
                        full_cell: pu == 2,
                        cell_height: height,
                        size96: pcss == 1,
                    },
                    &buf,
                );
            }
            DcsKind::Udk => self.load_udk(p[0], p[1], p[2], &buf),
            DcsKind::Pfk => self.load_pfk(&buf),
            DcsKind::Macro => self.define_macro(p[0], p[1], p[2], &buf),
            DcsKind::Upss => {
                const KNOWN: [&[u8]; 12] =
                    [b"%5", b"\"?", b"\"4", b"%0", b"&4", b"<", b"A", b"B", b"F", b"H", b"M", b"L"];
                if p[0] <= 1 && KNOWN.contains(&buf.as_slice()) {
                    self.upss = (p[0] as u8, buf);
                }
            }
            DcsKind::Rsps => self.restore_presentation_state(p[0], &buf),
        }
    }

    fn key_memory_used(&self) -> usize {
        let udk: usize = self.udk.values().map(Vec::len).sum();
        let pfk: usize = self
            .pfk
            .values()
            .map(|a| match a {
                KeyAction::Uds { bytes, .. } => bytes.len(),
                _ => 0,
            })
            .sum();
        udk + pfk
    }

    /// DECUDK. `clear`: 0 clears first, 1 only replaces; `lock`: 0 locks after loading;
    /// `modifier`: 0/2 shifted, 1 unshifted, 3 and 4 alternates.
    fn load_udk(&mut self, clear: u16, lock: u16, modifier: u16, data: &[u8]) {
        if self.udk_locked {
            return;
        }
        let plane = match modifier {
            0 | 2 => 2u8,
            1 => 1,
            3 => 3,
            4 => 4,
            _ => return,
        };
        if clear == 0 {
            self.udk.retain(|&(_, pl), _| pl != plane);
        }
        for entry in data.split(|&b| b == b';') {
            if entry.is_empty() {
                continue;
            }
            let Some(slash) = entry.iter().position(|&b| b == b'/') else { break };
            let Some(key) = std::str::from_utf8(&entry[..slash]).ok().and_then(|k| k.parse::<u8>().ok()) else { break };
            let Some(bytes) = decode_hex(&entry[slash + 1..]) else { break };
            // The old definition is lost first, which frees its space.
            self.udk.remove(&(key, plane));
            if self.key_memory_used() + bytes.len() > KEY_MEMORY {
                break;
            }
            if !bytes.is_empty() {
                self.udk.insert((key, plane), bytes);
            }
        }
        if lock == 0 {
            self.udk_locked = true;
        }
    }

    /// DECPFK / DECPAK: `Key/Mod/Function/UDS/Direction; ...`.
    fn load_pfk(&mut self, data: &[u8]) {
        if self.udk_locked {
            return;
        }
        for entry in data.split(|&b| b == b';') {
            if entry.is_empty() {
                continue;
            }
            let f: Vec<&[u8]> = entry.split(|&b| b == b'/').collect();
            let num = |i: usize| -> Option<u16> {
                match f.get(i) {
                    None => Some(0),
                    Some(x) if x.is_empty() => Some(0),
                    Some(x) => std::str::from_utf8(x).ok().and_then(|t| t.parse().ok()),
                }
            };
            let (Some(key), Some(m), Some(func)) = (num(0), num(1), num(2)) else { break };
            if m > 8 {
                break;
            }
            let action = match func {
                0 => KeyAction::Inoperative,
                100 => {
                    let Some(bytes) = decode_hex(f.get(3).copied().unwrap_or(b"")) else { break };
                    let Some(direction) = num(4) else { break };
                    if bytes.len() > 255 || direction > 2 {
                        break;
                    }
                    KeyAction::Uds { bytes, direction: direction as u8 }
                }
                n => KeyAction::Local(n),
            };
            let k = (key, m.max(1) as u8);
            self.pfk.remove(&k);
            if self.key_memory_used()
                + match &action {
                    KeyAction::Uds { bytes, .. } => bytes.len(),
                    _ => 0,
                }
                > KEY_MEMORY
            {
                break;
            }
            self.pfk.insert(k, action);
        }
    }

    fn macro_bytes_used(&self) -> usize {
        self.macros.values().map(Vec::len).sum()
    }

    /// DECDMAC: `Pid ; Pdt ; Pen ! z data`.
    fn define_macro(&mut self, id: u16, pdt: u16, pen: u16, data: &[u8]) {
        if id > 63 || pdt > 1 || pen > 1 {
            return;
        }
        let body: Vec<u8> = if pen == 0 {
            // Graphic characters only: 2/0..7/14 and 10/0..15/15; formatting controls are dropped.
            data.iter().copied().filter(|&b| (0x20..=0x7E).contains(&b) || b >= 0xA0).collect()
        } else {
            let mut out = Vec::new();
            let mut i = 0;
            let mut digits: Vec<u8> = Vec::new();
            while i < data.len() {
                let b = data[i];
                if b == b'!' {
                    // Repeat: ! Pn ; hex pairs ;
                    let mut j = i + 1;
                    let mut n = 0usize;
                    let mut any = false;
                    while j < data.len() && data[j].is_ascii_digit() {
                        n = n.saturating_mul(10).saturating_add(usize::from(data[j] - b'0'));
                        any = true;
                        j += 1;
                    }
                    if j >= data.len() || data[j] != b';' {
                        return;
                    }
                    j += 1;
                    let start = j;
                    while j < data.len() && data[j] != b';' {
                        j += 1;
                    }
                    let Some(chunk) = decode_hex(&data[start..j]) else { return };
                    for _ in 0..(if any { n } else { 1 }) {
                        out.extend_from_slice(&chunk);
                        if out.len() > MACRO_MEMORY {
                            return;
                        }
                    }
                    i = j + 1;
                    continue;
                }
                if b.is_ascii_hexdigit() {
                    digits.push(b);
                    if digits.len() == 2 {
                        out.extend(decode_hex(&digits).unwrap_or_default());
                        digits.clear();
                    }
                } else if !(0x08..=0x0D).contains(&b) {
                    return;
                }
                i += 1;
            }
            if !digits.is_empty() {
                return;
            }
            out
        };
        if pdt == 1 {
            self.macros.clear();
        } else {
            self.macros.remove(&(id as u8));
        }
        if self.macro_bytes_used() + body.len() > MACRO_MEMORY {
            return;
        }
        self.macros.insert(id as u8, body);
    }

    // ---- printer ---------------------------------------------------------------

    fn inert_on(&self, mode: u16) -> bool {
        self.inert.get(&mode).copied().unwrap_or(false)
    }

    /// A glyph as the byte sent to the printer. TODO(verify): the printer character set (DECSPPCS).
    fn printer_byte(ch: char) -> u8 {
        let c = ch as u32;
        if c < 0x100 { c as u8 } else { b'?' }
    }

    fn page_line_bytes(&self, page: usize, row: usize) -> Vec<u8> {
        let line = &self.pages[page].lines[row];
        let cols = if line.attr.is_double() { self.cols / 2 } else { self.cols };
        let mut v: Vec<u8> = line.cells[..cols].iter().map(|c| Self::printer_byte(c.ch)).collect();
        while v.last() == Some(&b' ') {
            v.pop();
        }
        v
    }

    /// Print `rows` of `page` to `sink`, each line ending in CR LF.
    fn print_rows(&self, page: usize, rows: std::ops::RangeInclusive<usize>) -> Vec<u8> {
        let mut out = Vec::new();
        for r in rows {
            out.extend(self.page_line_bytes(page, r));
            out.extend_from_slice(b"\r\n");
        }
        out
    }

    /// MC with the ANSI and DEC-private parameters.
    fn media_copy(&mut self, private: bool, ps: u16) {
        let page = self.cur_page;
        let last = self.pages[page].lines.len() - 1;
        let ff = self.inert_on(18);
        match (private, ps) {
            (false, 0) => {
                // Print page: the scrolling region only unless DECPEX is set.
                let rows = if self.inert_on(19) { 0..=last } else { self.top..=self.bottom };
                let mut out = self.print_rows(page, rows);
                if ff {
                    out.push(0x0C);
                }
                self.printer_out.extend(out);
            }
            (false, 2) => {
                // Send screen data through the host port.
                let out = self.print_rows(page, 0..=last);
                self.out.extend(out);
            }
            (false, 4) => self.printer_controller = false,
            (false, 5) => {
                self.printer_controller = true;
                self.autoprint = false;
            }
            (false, 6) | (true, 9) => self.printer_to_host = true,
            (false, 7) | (true, 8) => self.printer_to_host = false,
            (true, 1) => {
                let mut out = self.page_line_bytes(page, self.row);
                out.extend_from_slice(b"\r\n");
                self.printer_out.extend(out);
            }
            (true, 4) => self.autoprint = false,
            (true, 5) => self.autoprint = true,
            (true, 10) => {
                // Composed main display: the whole screen, whatever DECPEX says.
                let mut out = self.print_rows(page, 0..=last);
                if ff {
                    out.push(0x0C);
                }
                self.printer_out.extend(out);
            }
            (true, 11) => {
                let mut out = Vec::new();
                for pg in 0..self.pages.len() {
                    let l = self.pages[pg].lines.len() - 1;
                    out.extend(self.print_rows(pg, 0..=l));
                    if ff {
                        out.push(0x0C);
                    }
                }
                self.printer_out.extend(out);
            }
            _ => {}
        }
    }

    /// Autoprint: the cursor line is printed as the cursor leaves it, ending in CR and the control
    /// character (LF, FF or VT) that moved it.
    fn autoprint_line(&mut self, terminator: u8) {
        if self.autoprint && !self.printer_controller && self.parked.is_none() {
            let mut out = self.page_line_bytes(self.cur_page, self.row);
            out.push(b'\r');
            out.push(terminator);
            self.printer_out.extend(out);
        }
    }

    /// Rebuild a control sequence as bytes for the printer (printer controller mode).
    fn rebuild_csi(p: &Params, inter: &[u8], marker: Option<u8>, fin: u8) -> Vec<u8> {
        let mut v = b"\x1b[".to_vec();
        v.extend(marker);
        let parts: Vec<String> = p.iter().map(|x| x.map(|n| n.to_string()).unwrap_or_default()).collect();
        v.extend_from_slice(parts.join(";").as_bytes());
        v.extend_from_slice(inter);
        v.push(fin);
        v
    }

    /// Keep a sequence that did nothing, if asked to.
    fn note_unhandled(&mut self, seq: Vec<u8>) {
        if self.record_unhandled && self.unhandled.len() < UNHANDLED_LIMIT {
            self.unhandled.push(seq);
        }
    }

    fn send_dcs(&mut self, body: &[u8]) {
        let mut v = self.dcs_intro().to_vec();
        v.extend_from_slice(body);
        v.extend_from_slice(self.st());
        self.out.extend_from_slice(&v);
    }

    /// DECRQPSR: 1 = cursor information report (DECCIR), 2 = tab stop report (DECTABSR).
    ///
    /// TODO(verify): the DECCIR field layout is not in the manual text; this is the DEC VT420/VT520
    /// format `Pr;Pc;Pp;Srend;Satt;Sflag;Pgl;Pgr;Scss;Sdesig`.
    fn presentation_report(&mut self, ps: u16) {
        match ps {
            1 => {
                let (r, c) = self.cursor_report_pos();
                let mut rend = 0x40u8;
                for (flag, bit) in [(Attr::BOLD, 1), (Attr::UNDERLINE, 2), (Attr::BLINK, 4), (Attr::REVERSE, 8)] {
                    if self.attr.has(flag) {
                        rend |= bit;
                    }
                }
                let att = 0x40u8 | u8::from(self.protect);
                let mut flags = 0x40u8;
                if self.modes.origin {
                    flags |= 1;
                }
                match self.ss {
                    Some(2) => flags |= 2,
                    Some(3) => flags |= 4,
                    _ => {}
                }
                if self.wrap_pending {
                    flags |= 8;
                }
                let mut css = 0x40u8;
                let mut desig = Vec::new();
                for (i, set) in self.g.iter().enumerate() {
                    if set.is_96() {
                        css |= 1 << i;
                    }
                    desig.extend(self.designator(*set));
                }
                let mut body = format!("1$u{};{};{};", r, c, self.cur_page + 1).into_bytes();
                body.push(rend);
                body.push(b';');
                body.push(att);
                body.push(b';');
                body.push(flags);
                body.extend_from_slice(format!(";{};{};", self.gl, self.gr).as_bytes());
                body.push(css);
                body.push(b';');
                body.extend(desig);
                self.send_dcs(&body);
            }
            2 => {
                let cols: Vec<String> =
                    (0..self.cols).filter(|&c| self.tabs[c]).map(|c| (c + 1).to_string()).collect();
                let body = format!("2$u{}", cols.join("/"));
                self.send_dcs(body.as_bytes());
            }
            _ => {}
        }
    }

    /// DECRSPS: restore from a DECCIR (Ps 1) or DECTABSR (Ps 2) data string.
    fn restore_presentation_state(&mut self, ps: u16, data: &[u8]) {
        match ps {
            2 => {
                self.tabs = [false; MAX_COLS];
                for part in data.split(|&b| b == b'/') {
                    let Some(col) = std::str::from_utf8(part).ok().and_then(|t| t.parse::<usize>().ok()) else { return };
                    if col == 0 || col > MAX_COLS {
                        return;
                    }
                    self.tabs[col - 1] = true;
                }
            }
            1 => {
                let f: Vec<&[u8]> = data.split(|&b| b == b';').collect();
                if f.len() < 10 {
                    return;
                }
                let num = |i: usize| std::str::from_utf8(f[i]).ok().and_then(|t| t.parse::<usize>().ok());
                let (Some(r), Some(c), Some(pg), Some(gl), Some(gr)) = (num(0), num(1), num(2), num(6), num(7)) else { return };
                let ch = |i: usize| f[i].first().copied().unwrap_or(0x40);
                if gl > 3 || gr > 3 || r == 0 || c == 0 || pg == 0 {
                    return;
                }
                let (rend, att, flags, css) = (ch(3), ch(4), ch(5), ch(8));
                // Restore the character sets from Sdesig: one designator per set, G0 first.
                let desig = f[9..].join(&b';');
                let mut rest = desig.as_slice();
                let mut sets = [Charset::Ascii; 4];
                for (i, set) in sets.iter_mut().enumerate() {
                    let is96 = css >> i & 1 == 1;
                    let mut found = None;
                    for len in 1..=rest.len().min(3) {
                        if let Some(cs) = self.charset_lookup(is96, &rest[..len]) {
                            found = Some((cs, len));
                            break;
                        }
                    }
                    let Some((cs, len)) = found else { return };
                    *set = cs;
                    rest = &rest[len..];
                }
                self.cur_page = (pg - 1).min(self.pages.len() - 1);
                self.modes.origin = flags & 1 != 0;
                self.attr = Attr::default();
                for (bit, flag) in [(1, Attr::BOLD), (2, Attr::UNDERLINE), (4, Attr::BLINK), (8, Attr::REVERSE)] {
                    self.attr.set(flag, rend & bit != 0);
                }
                self.protect = att & 1 != 0;
                self.ss = if flags & 2 != 0 {
                    Some(2)
                } else if flags & 4 != 0 {
                    Some(3)
                } else {
                    None
                };
                self.g = sets;
                self.gl = gl;
                self.gr = gr;
                self.move_to(r - 1, c - 1);
                self.wrap_pending = flags & 8 != 0 && self.modes.autowrap;
            }
            _ => {}
        }
    }

    fn esc_vt52(&mut self, fin: u8) {
        match fin {
            b'A' => self.cursor_up(1),
            b'B' => self.cursor_down(1),
            b'C' => self.cursor_forward(1),
            b'D' => self.cursor_back(1),
            b'F' => self.vt52_graphics = true,
            b'G' => self.vt52_graphics = false,
            b'H' => {
                self.row = 0;
                self.col = 0;
            }
            b'I' => self.reverse_index(),
            b'J' => {
                self.erase_in_display(0, false);
            }
            b'K' => {
                self.erase_in_line(0, false);
            }
            b'Y' => self.vt52_dca = Some(Vec::new()),
            b'Z' => self.send(b"\x1b/Z"),
            b'=' => self.modes.nkm = true,
            b'>' => self.modes.nkm = false,
            b'<' => {
                self.modes.ansi = true;
                self.vt52_graphics = false;
            }
            _ => {}
        }
    }
}

/// Decode pairs of hex digits; `None` on an odd count or an invalid digit.
fn decode_hex(d: &[u8]) -> Option<Vec<u8>> {
    if d.len() % 2 != 0 {
        return None;
    }
    d.chunks(2)
        .map(|p| {
            let h = |b: u8| char::from(b).to_digit(16);
            Some((h(p[0])? * 16 + h(p[1])?) as u8)
        })
        .collect()
}

/// Character code used by checksums: the byte value for Latin-1, the code point's low byte otherwise.
fn cell_code(ch: char) -> u32 {
    let c = ch as u32;
    if c < 0x100 { c } else { c & 0xFF }
}

/// The default G0..G3: ASCII in G0 and the VT default character set (Set-Up) in the others.
/// TODO(verify): which of G1-G3 hold it, and GR = G2, against a real terminal.
fn default_g(latin1: bool) -> [Charset; 4] {
    let sup = if latin1 { Charset::Latin1 } else { Charset::DecSupplemental };
    [Charset::Ascii, sup, sup, sup]
}

impl Perform for Core {
    fn print(&mut self, b: u8) {
        if self.printer_controller {
            self.printer_out.push(b);
            return;
        }
        if let Some(mut dca) = self.vt52_dca.take() {
            dca.push(b);
            if dca.len() < 2 {
                self.vt52_dca = Some(dca);
            } else {
                let row = usize::from(dca[0].saturating_sub(0x20)).min(self.rows - 1);
                let col = usize::from(dca[1].saturating_sub(0x20)).min(self.cols - 1);
                self.row = row;
                self.col = col;
                self.wrap_pending = false;
            }
            return;
        }
        let ch = if !self.modes.ansi && self.vt52_graphics && (0x5E..=0x7E).contains(&b) {
            // TODO(verify): VT52 graphics set differs from DEC special graphics.
            Charset::DecSpecial.map(b)
        } else {
            self.glyph_for(b)
        };
        self.put_char(ch);
    }

    fn execute(&mut self, b: u8) {
        if self.printer_controller {
            // Everything except NUL, XON and XOFF goes to the printer.
            if !matches!(b, 0x00 | 0x11 | 0x13) {
                self.printer_out.push(b);
            }
            return;
        }
        match b {
            0x05 => {
                let ab = self.answerback.clone();
                self.send(&ab);
            }
            0x07 => self.bells += 1,
            0x08 => self.backspace(),
            0x09 => self.horizontal_tab(),
            0x0A..=0x0C => {
                self.autoprint_line(b);
                self.line_feed();
            }
            0x0D => self.carriage_return(),
            0x0E => self.gl = 1,
            0x0F => self.gl = 0,
            0x84 => self.index(),
            0x85 => {
                self.index();
                self.carriage_return();
            }
            0x88 => self.tabs[self.col.min(MAX_COLS - 1)] = true,
            0x8D => self.reverse_index(),
            0x96 => self.spa = true,
            0x97 => self.spa = false,
            0x8E => self.ss = Some(2),
            0x8F => self.ss = Some(3),
            _ => {}
        }
    }

    fn esc(&mut self, inter: &[u8], fin: u8) {
        if self.printer_controller {
            let mut v = vec![0x1b];
            v.extend_from_slice(inter);
            v.push(fin);
            self.printer_out.extend(v);
            return;
        }
        if !self.modes.ansi {
            if inter.is_empty() {
                self.esc_vt52(fin);
            }
            return;
        }
        match (inter, fin) {
            ([], b'7') => self.save_cursor(),
            ([], b'8') => self.restore_cursor(),
            ([], b'D') => self.index(),
            ([], b'E') => {
                self.index();
                self.carriage_return();
            }
            ([], b'H') => self.tabs[self.col.min(MAX_COLS - 1)] = true,
            ([], b'V') => self.spa = true,
            ([], b'W') => self.spa = false,
            ([], b'M') => self.reverse_index(),
            ([], b'N') if self.level >= 2 => self.ss = Some(2),
            ([], b'O') if self.level >= 2 => self.ss = Some(3),
            ([], b'c') => self.hard_reset(),
            ([], b'=') => self.modes.nkm = true,
            ([], b'>') => self.modes.nkm = false,
            // LS2, LS3, LS3R, LS2R and LS1R: VT100 mode has only G0 and G1 (VT420 manual, Table 4-1).
            ([], b'n') if self.level >= 2 => self.gl = 2,
            ([], b'o') if self.level >= 2 => self.gl = 3,
            ([], b'|') if self.level >= 2 => self.gr = 3,
            ([], b'}') if self.level >= 2 => self.gr = 2,
            ([], b'~') if self.level >= 2 => self.gr = 1,
            ([], b'6') if self.level >= 4 => {
                // DECBI: back index.
                if self.col == self.lm() {
                    self.insert_columns(self.lm(), 1);
                } else if self.col > 0 {
                    self.col -= 1;
                }
                self.wrap_pending = false;
            }
            ([], b'9') if self.level >= 4 => {
                // DECFI: forward index.
                if self.col == self.rm() {
                    self.delete_columns(self.lm(), 1);
                } else if self.col + 1 < self.cols {
                    self.col += 1;
                }
                self.wrap_pending = false;
            }
            ([], b'Z') if self.level < 4 => self.primary_da(),
            ([b'#'], b'3') if !self.modes.lrmm => {
                let r = self.row;
                self.page().lines[r].attr = LineAttr::DoubleTop;
            }
            ([b'#'], b'4') if !self.modes.lrmm => {
                let r = self.row;
                self.page().lines[r].attr = LineAttr::DoubleBottom;
            }
            ([b'#'], b'5') if !self.modes.lrmm => {
                let r = self.row;
                self.page().lines[r].attr = LineAttr::Single;
            }
            ([b'#'], b'6') if !self.modes.lrmm => {
                let r = self.row;
                self.page().lines[r].attr = LineAttr::DoubleWidth;
            }
            ([b'#'], b'8') => {
                // DECALN: fill with E, reset margins, home.
                self.reset_margins();
                self.modes.origin = false;
                for l in &mut self.pages[self.cur_page].lines {
                    l.attr = LineAttr::Single;
                    for c in &mut l.cells {
                        *c = Cell { ch: 'E', attr: Attr::default(), protected: false, guarded: false };
                    }
                }
                self.home();
            }
            // S7C1T and S8C1T are ignored in VT100 mode (S7C1T/S8C1T in the manual, Table 4-1).
            ([b' '], b'F') if self.level >= 2 => self.tx_8bit_c1 = false,
            ([b' '], b'G') if self.level >= 2 => self.tx_8bit_c1 = true,
            // ANSI conformance levels (manual, ACS): levels 1 and 2 put ASCII in G0 and ISO Latin-1
            // in G1 and map G0 to GL and G1 to GR; level 3 maps ASCII into G0 and GL only.
            ([b' '], b'L' | b'M') if self.level >= 4 => {
                self.g[0] = Charset::Ascii;
                self.g[1] = Charset::Latin1;
                self.gl = 0;
                self.gr = 1;
            }
            ([b' '], b'N') if self.level >= 4 => {
                self.g[0] = Charset::Ascii;
                self.gl = 0;
            }
            (i, f) if matches!(i.first(), Some(b'(')) => self.designate(0, i, f),
            (i, f) if matches!(i.first(), Some(b')' | b'-')) => self.designate(1, i, f),
            (i, f) if matches!(i.first(), Some(b'*' | b'.')) => self.designate(2, i, f),
            (i, f) if matches!(i.first(), Some(b'+' | b'/')) => self.designate(3, i, f),
            _ => {
                let mut v = vec![0x1b];
                v.extend_from_slice(inter);
                v.push(fin);
                self.note_unhandled(v);
            }
        }
    }


    fn csi(&mut self, p: &Params, inter: &[u8], marker: Option<u8>, fin: u8) {
        if self.printer_controller && !(marker.is_none() && inter.is_empty() && fin == b'i' && p.get0(0) == 4) {
            // Printer controller mode: forward everything but the sequence that ends the mode.
            let v = Self::rebuild_csi(p, inter, marker, fin);
            self.printer_out.extend(v);
            return;
        }
        if !self.modes.ansi {
            return;
        }
        let n = |i: usize| usize::from(p.num(i, 1));
        match (marker, inter, fin) {
            (None, [], b'A') => self.cursor_up(n(0)),
            (None, [], b'B' | b'e') => self.cursor_down(n(0)),
            (None, [], b'C' | b'a') => self.cursor_forward(n(0)),
            (None, [], b'D') => self.cursor_back(n(0)),
            (None, [], b'E') => {
                self.cursor_down(n(0));
                self.carriage_return();
            }
            (None, [], b'F') => {
                self.cursor_up(n(0));
                self.carriage_return();
            }
            (None, [], b'G' | b'`') => {
                let row = self.row;
                let col = n(0) - 1;
                let base = if self.modes.origin { self.lm() } else { 0 };
                let lim = if self.modes.origin { self.rm() } else { self.line_cols(row) - 1 };
                self.col = (base + col).min(lim);
                self.wrap_pending = false;
            }
            (None, [], b'H' | b'f') => self.move_to(n(0) - 1, n(1) - 1),
            (None, [], b'I') => {
                for _ in 0..n(0) {
                    self.horizontal_tab();
                }
            }
            (None, [], b'Z') => self.back_tab(n(0)),
            (None, [], b'd') => {
                let col = self.col;
                let base = if self.modes.origin { self.top } else { 0 };
                let lim = if self.modes.origin { self.bottom } else { self.rows - 1 };
                self.row = (base + n(0) - 1).min(lim);
                self.col = col;
                self.wrap_pending = false;
            }
            (None, [], b'J') => self.erase_in_display(p.get0(0), false),
            (None, [], b'K') => self.erase_in_line(p.get0(0), false),
            // DECSED, DECSEL, DECSCA, ICH, ECH: the VT520 manual says level 4, but the VT420 manual
            // (Table 4-1) and the VT320 guide ("VT300 mode only") make level 1 the only one without them,
            // and the VT220 had them too. They work at level 2 and above.
            (Some(b'?'), [], b'J') if self.level >= 2 => self.erase_in_display(p.get0(0), true),
            (Some(b'?'), [], b'K') if self.level >= 2 => self.erase_in_line(p.get0(0), true),
            (None, [], b'L') => self.insert_lines(n(0)),
            (None, [], b'M') => self.delete_lines(n(0)),
            (None, [], b'@') if self.level >= 2 => {
                if self.col >= self.lm() && self.col <= self.rm() {
                    let (row, col, rm) = (self.row, self.col, self.rm());
                    self.insert_cells(row, col, rm, n(0));
                    self.wrap_pending = false;
                }
            }
            (None, [], b'P') => {
                if self.col >= self.lm() && self.col <= self.rm() {
                    let (row, col, rm) = (self.row, self.col, self.rm());
                    self.delete_cells(row, col, rm, n(0));
                    self.wrap_pending = false;
                }
            }
            // The manual makes ECH a level 4 function, but VMS puts a VT500 into VT200 mode (level 2)
            // with DECSCL and its programs then use ECH to erase pop-up menus. Hosts clearly expect it
            // to work there, so it is available at every level above VT100 mode.
            (None, [], b'X') if self.level >= 2 => {
                let (row, col) = (self.row, self.col);
                self.erase_cells(row, col, col + n(0) - 1, Erase::Normal);
                self.wrap_pending = false;
            }
            (None, [], b'U') => {
                let k = p.get0(0).max(1) as isize;
                self.goto_page(self.cur_page as isize + k, true);
            }
            (None, [], b'V') => {
                let k = p.get0(0).max(1) as isize;
                self.goto_page(self.cur_page as isize - k, true);
            }
            (None, [b' '], b'P') => self.goto_page(p.num(0, 1) as isize - 1, false),
            (None, [b' '], b'Q') => {
                let k = p.num(0, 1) as isize;
                self.goto_page(self.cur_page as isize + k, false);
            }
            (None, [b' '], b'R') => {
                let k = p.num(0, 1) as isize;
                self.goto_page(self.cur_page as isize - k, false);
            }
            (None, [], b'i') => self.media_copy(false, p.get0(0)),
            (Some(b'?'), [], b'i') => self.media_copy(true, p.get0(0)),
            (None, [b','], b'z') => {
                if matches!(p.get0(0), 0..=2) {
                    self.dlda = p.get0(0).max(1) as u8;
                }
            }
            (None, [b'*'], b'z') if self.level >= 4 => {
                if let Some(m) = self.macros.get(&(p.get0(0).min(255) as u8)) {
                    let m = m.clone();
                    self.pending.extend_from_slice(&m);
                }
            }
            (None, [b'$'], b'w') if self.level >= 4 => self.presentation_report(p.get0(0)),
            (None, [b'&'], b'u') if self.level >= 2 => {
                let (pn, name) = self.upss.clone();
                let mut body = format!("{pn}!u").into_bytes();
                body.extend(name);
                self.send_dcs(&body);
            }
            (None, [b'$'], b'r') if self.level >= 4 => self.change_attrs_rect(p, false),
            (None, [b'$'], b't') if self.level >= 4 => self.change_attrs_rect(p, true),
            (None, [b'*'], b'x') if self.level >= 4 => self.sace_rect = p.get0(0) == 2,
            (None, [b'$'], b'~') if self.level >= 4 => self.select_status_type(p.get0(0)),
            (None, [b'$'], b'}') if self.level >= 4 => match p.get0(0) {
                0 => self.exit_status_line(),
                1 => self.enter_status_line(),
                _ => {}
            },
            (None, [], b'S') if self.level >= 4 => self.scroll_up(self.top, self.bottom, n(0)),
            (None, [], b'T') if self.level >= 4 && p.len() <= 1 => self.scroll_down(self.top, self.bottom, n(0)),
            (None, [], b'b') => {
                if let Some(ch) = self.last_char {
                    for _ in 0..n(0).min(MAX_COLS * 2) {
                        self.put_char(ch);
                    }
                }
            }
            (None, [], b'g') => match p.get0(0) {
                0 => self.tabs[self.col.min(MAX_COLS - 1)] = false,
                3 => self.tabs = [false; MAX_COLS],
                _ => {}
            },
            (None, [], b'm') => self.sgr(p),
            (None, [], b'r') => {
                let top = n(0) - 1;
                let bottom = match p.raw(1) {
                    None | Some(0) => self.rows - 1,
                    Some(v) => usize::from(v).min(self.rows) - 1,
                };
                if top < bottom {
                    self.top = top;
                    self.bottom = bottom;
                    self.home();
                }
            }
            (None, [], b's') if self.modes.lrmm => {
                let left = n(0) - 1;
                let right = match p.raw(1) {
                    None | Some(0) => self.cols - 1,
                    Some(v) => usize::from(v).min(self.cols) - 1,
                };
                if left < right {
                    self.left = left;
                    self.right = right;
                    self.home();
                }
            }
            (None, [], b'h') | (None, [], b'l') => {
                for v in p.iter() {
                    self.set_ansi_mode(v.unwrap_or(0), fin == b'h');
                }
            }
            (Some(b'?'), [], b'h') | (Some(b'?'), [], b'l') => {
                for v in p.iter() {
                    self.set_private_mode(v.unwrap_or(0), fin == b'h');
                }
            }
            (None, [b'$'], b'p') if self.level >= 3 => self.report_mode(false, p.get0(0)),
            (Some(b'?'), [b'$'], b'p') if self.level >= 3 => self.report_mode(true, p.get0(0)),
            (None, [], b'c') if p.get0(0) == 0 => self.primary_da(),
            (Some(b'>'), [], b'c') if p.get0(0) == 0 => {
                // DA2: terminal 64 (VT520), firmware 2.0, standard keyboard option 0.
                self.send_csi(">64;20;1c");
            }
            (Some(b'='), [], b'c') if p.get0(0) == 0 && self.level >= 4 => {
                let mut v = self.dcs_intro().to_vec();
                v.extend_from_slice(b"!|00010205");
                v.extend_from_slice(self.st());
                self.out.extend_from_slice(&v);
            }
            (None, [], b'n') => match p.get0(0) {
                5 => self.send_csi("0n"),
                6 => {
                    let (r, c) = self.cursor_report_pos();
                    self.send_csi(&format!("{r};{c}R"));
                }
                _ => {}
            },
            (Some(b'?'), [], b'n') => match p.get0(0) {
                6 => {
                    let (r, c) = self.cursor_report_pos();
                    let pg = self.cur_page + 1;
                    self.send_csi(&format!("?{r};{c};{pg}R"));
                }
                15 => match self.printer_ready {
                    None => self.send_csi("?13n"),
                    Some(true) => self.send_csi("?10n"),
                    Some(false) => self.send_csi("?11n"),
                },
                25 if self.level >= 4 => self.send_csi("?20n"), // UDKs unlocked. TODO(verify)
                26 => {
                    // Keyboard report: North American PC keyboard (PCXAL), ready.
                    // The status parameter is sent only at VT level 4 or 5.
                    if self.level >= 4 {
                        self.send_csi("?27;1;0;5n");
                    } else {
                        self.send_csi("?27;1n");
                    }
                }
                62 => {
                    // DECMSR: free macro space in units of 16 bytes, rounded down.
                    let free = MACRO_MEMORY.saturating_sub(self.macro_bytes_used()) / 16;
                    self.send_csi(&format!("{free}*{{"));
                }
                63 => {
                    // DECCKSR: checksum of macro memory (no macros defined).
                    let pid = p.get0(1);
                    let mut v = self.dcs_intro().to_vec();
                    v.extend_from_slice(format!("{pid}!~0000").as_bytes());
                    v.extend_from_slice(self.st());
                    self.out.extend_from_slice(&v);
                }
                75 => self.send_csi("?70n"), // data integrity: ready
                _ => {}
            },
            (None, [b','], b'q') if self.level >= 4 || !self.modes.ansi => {
                // DECTID: select the terminal ID reported in DA1. No effect in VT52 mode.
                if self.modes.ansi && matches!(p.get0(0), 0 | 1 | 2 | 5 | 7 | 9 | 10) {
                    self.terminal_id = p.get0(0);
                }
            }
            (None, [b' '], b'q') => {
                if p.get0(0) <= 4 {
                    self.cursor_style = p.get0(0).max(1) as u8;
                }
            }
            (None, [b'"'], b'q') if self.level >= 2 => match p.get0(0) {
                0 | 2 => self.protect = false,
                1 => self.protect = true,
                _ => {}
            },
            (None, [b'"'], b'v') if self.level >= 2 => {
                // DECRQDE: report the displayed extent as DECRPDE (lines, columns, left column, top line, page).
                // The whole page is always displayed, so the extent is the page and the corner is 1,1. OpenVMS asks
                // this after login and waits several seconds for the answer if there is none.
                // TODO(verify): the manual lists DECRQDE for level 4 and above; answering from level 2 is deliberate,
                // since VMS asks again after it has selected VT200 mode.
                let body = format!("{};{};1;1;{}\"w", self.rows, self.cols, self.cur_page + 1);
                self.send_csi(&body);
            }
            (None, [b'"'], b'p') => {
                let level = p.get0(0);
                if (61..=65).contains(&level) {
                    // Manual: changing the operating level performs a hard reset (RIS), which clears the screen.
                    // Deliberate deviation: the text and the cursor stay. OpenVMS selects its level after it has
                    // printed the welcome and last-login lines, and xterm and PuTTY, which do not clear here, show them.
                    let kept = (self.pages.clone(), self.cur_page, self.row, self.col, self.rows, self.cols);
                    self.hard_reset();
                    if (self.rows, self.cols, self.pages.len()) == (kept.4, kept.5, kept.0.len()) {
                        self.pages = kept.0;
                        self.cur_page = kept.1;
                        self.row = kept.2;
                        self.col = kept.3;
                    }
                    self.level = (level - 60) as u8;
                    if level == 61 {
                        self.tx_8bit_c1 = false;
                    } else {
                        self.tx_8bit_c1 = matches!(p.raw(1), None | Some(0) | Some(2));
                    }
                }
            }
            (None, [b'!'], b'p') if self.level >= 2 => self.soft_reset(),
            (None, [b'$'], b'|') if self.level >= 2 => {
                let c = match p.get0(0) {
                    0 | 80 => Some(80),
                    132 => Some(132),
                    _ => None,
                };
                if let Some(c) = c {
                    self.set_columns(c);
                }
            }
            (None, [], b't') => {
                let want = usize::from(p.get0(0));
                // Below 24 this is not DECSLPP but a window operation of other terminals (ConPTY
                // sends `CSI 8 ; rows ; cols t` when it resizes), which a VT520 ignores.
                if want >= 24 {
                    let rows = SLPP_VALUES.iter().copied().find(|&v| v >= want).unwrap_or(72);
                    self.set_rows(rows);
                }
            }
            (Some(b'?'), [], b'W') if p.get0(0) == 5 => self.default_tabs(),
            (None, [b'$'], b'x') if self.level >= 4 => self.fill_rect(p),
            (None, [b'$'], b'z') if self.level >= 4 => self.erase_rect(p, false),
            (None, [b'$'], b'{') if self.level >= 4 => self.erase_rect(p, true),
            (None, [b'$'], b'v') if self.level >= 4 => self.copy_rect(p),
            (None, [b'*'], b'y') if self.level >= 4 => self.checksum_report(p),
            (None, [b'\''], b'}') if self.level >= 4 => {
                if self.in_margins() {
                    let col = self.col;
                    self.insert_columns(col, n(0));
                }
            }
            (None, [b'\''], b'~') if self.level >= 4 => {
                if self.in_margins() {
                    let col = self.col;
                    self.delete_columns(col, n(0));
                }
            }
            _ => {
                if self.record_unhandled {
                    let v = Self::rebuild_csi(p, inter, marker, fin);
                    self.note_unhandled(v);
                }
            }
        }
    }

    fn dcs_hook(&mut self, p: &Params, inter: &[u8], marker: Option<u8>, fin: u8) {
        let mut pv = [0u16; 8];
        for (i, v) in pv.iter_mut().enumerate() {
            *v = p.get0(i);
        }
        let kind = match (marker, inter, fin) {
            (None, [b'$'], b'q') if self.level >= 2 => {
                self.dcs = Dcs::Rqss(Vec::new());
                return;
            }
            (None, [], b'{') if self.level >= 2 => Some(DcsKind::Dld),
            (None, [], b'|') if self.level >= 3 => Some(DcsKind::Udk),
            (None, [b'"'], b'x' | b'z') if self.level >= 4 => Some(DcsKind::Pfk),
            (None, [b'!'], b'z') if self.level >= 4 => Some(DcsKind::Macro),
            (None, [b'!'], b'u') if self.level >= 2 => Some(DcsKind::Upss),
            (None, [b'$'], b't') if self.level >= 4 => Some(DcsKind::Rsps),
            _ => None,
        };
        self.dcs = match kind {
            Some(kind) => Dcs::Collect { kind, p: pv, buf: Vec::new() },
            None => {
                if self.record_unhandled {
                    let mut v = b"P".to_vec();
                    v.extend(marker);
                    v.extend(p.iter().map(|x| x.map(|n| n.to_string()).unwrap_or_default()).collect::<Vec<_>>().join(";").bytes());
                    v.extend_from_slice(inter);
                    v.push(fin);
                    self.note_unhandled(v);
                }
                Dcs::Ignore
            }
        };
    }

    fn dcs_put(&mut self, b: u8) {
        match &mut self.dcs {
            Dcs::Rqss(buf) => {
                if buf.len() < 16 {
                    buf.push(b);
                }
            }
            Dcs::Collect { buf, .. } => {
                if buf.len() < DCS_LIMIT {
                    buf.push(b);
                }
            }
            _ => {}
        }
    }

    fn dcs_unhook(&mut self) {
        match std::mem::replace(&mut self.dcs, Dcs::None) {
            Dcs::Rqss(buf) => self.rqss(&buf),
            Dcs::Collect { kind, p, buf } => self.finish_dcs(kind, p, buf),
            _ => {}
        }
    }

    fn string(&mut self, kind: u8, data: &[u8]) {
        // OSC 2 1 ; name = DECSWT (30 chars), OSC 2 L ; name = DECSIN (12 chars).
        // Other OSC/APC/PM/SOS strings are ignored.
        if kind != b']' {
            return;
        }
        let text = |d: &[u8], max: usize| d.iter().take(max).map(|&b| char::from(b)).collect::<String>();
        if let Some(name) = data.strip_prefix(b"21;") {
            self.window_title = text(name, 30);
        } else if let Some(name) = data.strip_prefix(b"2L;") {
            self.icon_name = text(name, 12);
        }
    }
}

/// The terminal modes that change what keys send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardModes {
    /// DECCKM: arrow keys send application (SS3) sequences.
    pub app_cursor: bool,
    /// DECNKM / DECKPAM: keypad sends application sequences.
    pub app_keypad: bool,
    /// DECBKM: the backarrow key sends BS (otherwise DEL).
    pub backarrow_sends_bs: bool,
    /// DECANM reset: VT52 mode.
    pub vt52: bool,
    /// LNM: Enter sends CR LF.
    pub newline: bool,
    /// KAM: the keyboard is locked.
    pub locked: bool,
    /// S8C1T: key sequences use 8-bit C1 controls.
    pub c1_8bit: bool,
    /// DECKBUM: main keys are data processing keys.
    pub data_processing: bool,
    /// DECARM: autorepeat enabled.
    pub autorepeat: bool,
    /// Conformance level 1..=5.
    pub level: u8,
}

/// A VT520 terminal: feed it host bytes, read back replies and the screen.
pub struct Terminal {
    parser: Parser,
    core: Core,
    /// Decode host text as UTF-8 instead of the VT520's 8-bit character sets (an extension: the
    /// real terminal had no UTF-8 mode). Not part of Set-Up and not reset by RIS.
    utf8: bool,
    /// An incomplete UTF-8 sequence carried over from the previous `feed`.
    utf8_pending: Vec<u8>,
}

impl Default for Terminal {
    fn default() -> Self {
        Self::new()
    }
}

impl Terminal {
    pub fn new() -> Self {
        Self::with_config(TerminalConfig::default())
    }

    /// A terminal whose power-up state comes from `config` (the Set-Up values).
    pub fn with_config(config: TerminalConfig) -> Self {
        Terminal { parser: Parser::new(), core: Core::new(config), utf8: false, utf8_pending: Vec::new() }
    }

    /// The Set-Up values in force.
    pub fn config(&self) -> &TerminalConfig {
        &self.core.config
    }

    /// Change the Set-Up values: features that differ from the previous configuration take effect now.
    pub fn set_config(&mut self, config: TerminalConfig) {
        self.core.apply_config(config);
    }

    /// Process bytes received from the host.
    pub fn feed(&mut self, data: &[u8]) {
        if self.utf8 {
            self.feed_utf8(data);
        } else {
            // VT100 mode sets the eighth bit of every received character to 0 (VT420 manual, level 1).
            let mask = if self.core.level == 1 { 0x7F } else { 0xFF };
            for &b in data {
                self.parser.advance(&mut self.core, b & mask);
            }
        }
        self.run_pending_macros();
    }

    /// Whether host text is decoded as UTF-8.
    pub fn utf8(&self) -> bool {
        self.utf8
    }

    /// Start afresh for a new connection: the screen is cleared (what was on it moves into the
    /// scroll-back) and every mode returns to its Set-Up value (a hard reset), but the number of rows
    /// and columns is kept, as the window decides it.
    /// Unlike a soft reset (DECSTR) this does not turn autowrap off, which hosts do not expect.
    pub fn reset_keeping_size(&mut self) {
        let (cols, rows) = (self.core.cols, self.core.rows);
        self.parser = Parser::new();
        self.utf8_pending.clear();
        self.core.archive_screen();
        self.core.hard_reset();
        self.core.resize_window(cols, rows);
    }

    /// Say in the answer to DA1 that the terminal has ANSI colour (extension 22, as the VT525 does), so a host that
    /// asks, such as OpenVMS, can turn its colour on. Set when the colours are shown; off by default.
    pub fn set_reports_colour(&mut self, on: bool) {
        self.core.reports_colour = on;
    }

    /// Switch UTF-8 decoding on or off. In UTF-8 mode valid sequences are placed on the screen as
    /// they are, bypassing the VT character sets; ASCII still goes through G0, so `ESC ( 0` line
    /// drawing keeps working. Bytes that are not valid UTF-8 are treated as 8-bit text, as with the
    /// real terminal. A partial sequence is dropped when switching.
    pub fn set_utf8(&mut self, on: bool) {
        self.utf8 = on;
        self.utf8_pending.clear();
    }

    fn feed_utf8(&mut self, data: &[u8]) {
        for &b in data {
            self.utf8_byte(b);
        }
    }

    /// One byte in UTF-8 mode. Lenient: bytes that are not part of a valid UTF-8 sequence are handled
    /// as the 8-bit VT520 would (accented letters through the character sets, 0x80-0x9F as C1
    /// controls), so hosts that never heard of UTF-8 still work.
    fn utf8_byte(&mut self, b: u8) {
        if b < 0x80 {
            self.flush_utf8_as_8bit();
            self.parser.advance(&mut self.core, b);
            return;
        }
        if b >= 0xC0 {
            // A new sequence starts: whatever was pending was not UTF-8.
            self.flush_utf8_as_8bit();
        }
        self.utf8_pending.push(b);
        match std::str::from_utf8(&self.utf8_pending) {
            Ok(text) => {
                let chars: Vec<char> = text.chars().collect();
                self.utf8_pending.clear();
                for c in chars {
                    self.print_decoded(c);
                }
            }
            Err(e) if e.error_len().is_some() => {
                // Not UTF-8 after all. The first byte is 8-bit text; the rest may begin a sequence.
                let bytes = std::mem::take(&mut self.utf8_pending);
                self.parser.advance(&mut self.core, bytes[0]);
                for &x in &bytes[1..] {
                    self.utf8_byte(x);
                }
            }
            Err(_) => {} // incomplete: wait for the rest
        }
    }

    /// Give up on a partial UTF-8 sequence: its bytes are 8-bit characters.
    fn flush_utf8_as_8bit(&mut self) {
        for x in std::mem::take(&mut self.utf8_pending) {
            self.parser.advance(&mut self.core, x);
        }
    }

    /// Display a decoded character. Inside an escape or control string (an OSC title, say) it
    /// cannot be represented, so a question mark stands in.
    fn print_decoded(&mut self, c: char) {
        if !self.parser.is_ground() {
            self.parser.advance(&mut self.core, b'?');
        } else if self.core.printer_controller {
            let mut buf = [0u8; 4];
            self.core.printer_out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        } else {
            self.core.put_char(c);
        }
    }

    /// Macro invocations (DECINVM) are processed as if they had been received. Bounded so a
    /// macro that invokes itself cannot loop forever.
    fn run_pending_macros(&mut self) {
        let mut budget = 1usize << 16;
        while !self.core.pending.is_empty() && budget > 0 {
            let chunk = std::mem::take(&mut self.core.pending);
            budget = budget.saturating_sub(chunk.len());
            for &b in &chunk {
                self.parser.advance(&mut self.core, b);
            }
        }
        self.core.pending.clear();
    }

    /// Start or stop remembering the sequences that did nothing (see `take_unhandled`).
    pub fn set_record_unhandled(&mut self, on: bool) {
        self.core.record_unhandled = on;
        self.core.unhandled.clear();
    }

    /// The sequences ignored since the last call, each rebuilt in 7-bit form. Empty unless recording is on.
    /// A query among them is one the host will wait for in vain.
    pub fn take_unhandled(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.core.unhandled)
    }

    /// Bytes the terminal wants to send to the host (replies to queries). Drains the queue.
    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.core.out)
    }

    pub fn rows(&self) -> usize {
        self.core.rows
    }

    /// Resize the display to fit a window; see `Core::resize_window`.
    pub fn resize_window(&mut self, cols: usize, rows: usize) {
        self.core.resize_window(cols, rows);
    }

    pub fn cols(&self) -> usize {
        self.core.cols
    }

    /// Lines held in the scroll-back.
    pub fn history_len(&self) -> usize {
        self.core.history.len()
    }

    /// The most lines of scroll-back kept; the oldest go first.
    pub fn scrollback_limit(&self) -> usize {
        self.core.history_limit
    }

    /// Keep at most `limit` lines of scroll-back (0 turns it off), dropping the oldest now if need be.
    pub fn set_scrollback_limit(&mut self, limit: usize) {
        self.core.history_limit = limit;
        while self.core.history.len() > limit {
            self.core.history.pop_front();
        }
    }

    /// Forget the scroll-back.
    pub fn clear_scrollback(&mut self) {
        self.core.history.clear();
    }

    /// How many lines have ever scrolled off the top of the screen. A line keeps the number it had
    /// when it was on screen: screen row `r` is line `scrolled_total() + r`, and the scroll-back
    /// holds the lines `scrolled_total() - history_len()` up to `scrolled_total() - 1`.
    pub fn scrolled_total(&self) -> usize {
        self.core.scrolled_total
    }

    /// The number of the oldest line still held.
    pub fn first_line(&self) -> usize {
        self.core.scrolled_total - self.core.history.len()
    }

    /// The number of the last screen row.
    pub fn last_line(&self) -> usize {
        self.core.scrolled_total + self.core.rows.saturating_sub(1)
    }

    /// The cell at a column of line `id` (see `scrolled_total`): from the scroll-back or the screen.
    /// A line that is no longer held, and columns past the end of a stored line, are blank.
    pub fn cell_at_line(&self, id: usize, col: usize) -> Cell {
        let total = self.core.scrolled_total;
        if id >= total {
            let row = id - total;
            return if row < self.core.rows && col < self.core.cols { *self.cell(row, col) } else { Cell::default() };
        }
        id.checked_sub(self.first_line()).and_then(|i| self.core.history.get(i)).and_then(|l| l.cells.get(col).copied()).unwrap_or_default()
    }

    /// The attribute (single or double width and height) of line `id`.
    pub fn line_attr_at_line(&self, id: usize) -> LineAttr {
        let total = self.core.scrolled_total;
        if id >= total {
            let row = id - total;
            return if row < self.core.rows { self.line_attr(row) } else { LineAttr::Single };
        }
        id.checked_sub(self.first_line()).and_then(|i| self.core.history.get(i)).map_or(LineAttr::Single, |l| l.attr)
    }

    pub fn cell(&self, row: usize, col: usize) -> &Cell {
        &self.core.pages[self.core.cur_page].lines[row].cells[col]
    }

    pub fn line_attr(&self, row: usize) -> LineAttr {
        self.core.pages[self.core.cur_page].lines[row].attr
    }

    /// Cursor position as (row, col), 0-based.
    pub fn cursor(&self) -> (usize, usize) {
        (self.core.row, self.core.col)
    }

    pub fn cursor_visible(&self) -> bool {
        self.core.modes.tcem
    }

    pub fn reverse_screen(&self) -> bool {
        self.core.modes.scnm
    }

    pub fn bell_count(&self) -> u32 {
        self.core.bells
    }

    /// Text of one row with trailing blanks trimmed.
    pub fn line_text(&self, row: usize) -> String {
        let cols = self.core.cols;
        let s: String = (0..cols).map(|c| self.cell(row, c).ch).collect();
        s.trim_end().to_string()
    }

    /// All rows as text, one per line, trailing blanks trimmed.
    pub fn text(&self) -> String {
        (0..self.rows()).map(|r| self.line_text(r)).collect::<Vec<_>>().join("\n")
    }

    /// The bitmap for a soft-font character cell (see `charset::drcs_decode`), for the screen size in use.
    /// `None` means the character is undefined: display a reverse question mark.
    pub fn drcs_glyph(&self, ch: char) -> Option<&crate::drcs::Glyph> {
        let (name, pos) = crate::charset::drcs_decode(ch)?;
        self.core.fonts.glyph(name, pos, self.core.cols, self.core.rows)
    }

    /// A DECUDK definition for key selector `key` (11..=34) in modifier plane `plane`
    /// (1 unshifted, 2 shifted, 3 alternate unshifted, 4 alternate shifted).
    pub fn udk(&self, key: u8, plane: u8) -> Option<&[u8]> {
        self.core.udk.get(&(key, plane)).map(Vec::as_slice)
    }

    /// A DECPFK definition for a key station and modifier (1 normal .. 8 Alt+Ctrl+Shift).
    pub fn programmed_key(&self, station: u16, modifier: u8) -> Option<&KeyAction> {
        self.core.pfk.get(&(station, modifier.max(1)))
    }

    /// Are the programmable keys locked against redefinition? Only Set-Up can unlock them.
    pub fn udk_locked(&self) -> bool {
        self.core.udk_locked
    }

    /// Set-Up's lock/unlock of the programmable keys.
    pub fn set_udk_locked(&mut self, locked: bool) {
        self.core.udk_locked = locked;
    }

    /// Clear every programmable key (Set-Up "Recall key definitions", DECPKA).
    pub fn clear_programmed_keys(&mut self) {
        self.core.udk.clear();
        self.core.pfk.clear();
    }

    /// Bytes the terminal has sent to the printer since the last call (print page, autoprint and
    /// printer controller mode).
    pub fn take_printer_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.core.printer_out)
    }

    /// Tell the terminal whether a printer is attached (`None`) and whether it is ready; this is
    /// what the printer status report (DSR ? 15 n) says.
    pub fn set_printer_status(&mut self, status: Option<bool>) {
        self.core.printer_ready = status;
    }

    /// Is the terminal in printer controller mode (host data goes to the printer)?
    pub fn printer_controller_mode(&self) -> bool {
        self.core.printer_controller
    }

    /// Window title set with DECSWT (`OSC 2 1 ; name ST`).
    pub fn window_title(&self) -> &str {
        &self.core.window_title
    }

    /// Icon name set with DECSIN (`OSC 2 L ; name ST`).
    pub fn icon_name(&self) -> &str {
        &self.core.icon_name
    }

    /// Status line type: 0 none, 1 indicator, 2 host-writable.
    pub fn status_line_type(&self) -> u8 {
        self.core.status_type
    }

    fn status_cells(&self) -> &[Cell] {
        let pg = if self.core.parked.is_some() {
            self.core.pages.last().unwrap_or(&self.core.status_page)
        } else {
            &self.core.status_page
        };
        &pg.lines[0].cells[..self.core.cols]
    }

    /// Text of the host-writable status line (trailing blanks trimmed).
    pub fn status_line_text(&self) -> String {
        let s: String = self.status_cells().iter().map(|c| c.ch).collect();
        s.trim_end().to_string()
    }

    /// Cells of the host-writable status line, for rendering.
    pub fn status_line_cells(&self) -> &[Cell] {
        self.status_cells()
    }

    /// Is the status line (rather than the main display) receiving host data?
    pub fn status_line_active(&self) -> bool {
        self.core.parked.is_some()
    }

    /// Current page number (1-based) and number of pages.
    pub fn page_info(&self) -> (usize, usize) {
        match &self.core.parked {
            Some(m) => (m.cur_page + 1, m.pages.len()),
            None => (self.core.cur_page + 1, self.core.pages.len()),
        }
    }

    /// Modes that affect what the keyboard sends.
    pub fn keyboard_modes(&self) -> KeyboardModes {
        let c = &self.core;
        KeyboardModes {
            app_cursor: c.modes.ckm,
            app_keypad: c.modes.nkm,
            backarrow_sends_bs: c.inert_on(67),
            vt52: !c.modes.ansi,
            newline: c.modes.lnm,
            locked: c.modes.kam,
            c1_8bit: c.tx_8bit_c1,
            data_processing: c.inert_on(68),
            autorepeat: c.modes.arm,
            level: c.level,
        }
    }

    pub fn set_answerback(&mut self, msg: &[u8]) {
        self.core.answerback = msg.to_vec();
    }

    /// 8-bit data path: treat 0x80..=0x9F as C1 controls (default) or as graphic characters.
    pub fn set_c1_controls(&mut self, enabled: bool) {
        self.core.c1_enabled = enabled;
        self.parser.set_c1(enabled);
    }
}
