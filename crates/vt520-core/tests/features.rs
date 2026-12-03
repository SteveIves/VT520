//! Behaviour of the larger control-function groups: pages, attribute rectangles, status line,
//! titles, national and soft character sets, user-defined keys. Each test names its source.

use vt520_core::{Attr, Terminal};

fn term(input: &str) -> Terminal {
    let mut t = Terminal::new();
    t.feed(input.as_bytes());
    t
}

fn reply(t: &mut Terminal) -> String {
    t.take_output().iter().map(|&b| char::from(b)).collect()
}

// ---- pages (NP, PP, PPA, PPR, PPB) ----------------------------------------

#[test]
fn next_and_preceding_page_move_to_home() {
    // Manual, NP/PP: 24-line mode has 3 pages; the cursor goes to the home position.
    let mut t = term("\x1b[5;5Hx\x1b[U");
    assert_eq!(t.page_info(), (2, 3));
    assert_eq!(t.cursor(), (0, 0));
    assert_eq!(t.cell(4, 4).ch, ' ');
    t.feed(b"\x1b[3U");
    assert_eq!(t.page_info(), (3, 3), "stops at the last page");
    t.feed(b"\x1b[V\x1b[V\x1b[V");
    assert_eq!(t.page_info(), (1, 3), "stops at the first page");
    assert_eq!(t.cell(4, 4).ch, 'x');
}

#[test]
fn page_position_commands_keep_row_and_column() {
    // Manual, PPA/PPR/PPB.
    let mut t = term("\x1b[5;7H\x1b[3 P");
    assert_eq!(t.page_info(), (3, 3));
    assert_eq!(t.cursor(), (4, 6));
    t.feed(b"\x1b[ R");
    assert_eq!(t.page_info(), (2, 3));
    t.feed(b"\x1b[9 Q");
    assert_eq!(t.page_info(), (3, 3));
    t.feed(b"\x1b[ P");
    assert_eq!(t.page_info(), (1, 3), "PPA defaults to page 1");
}

#[test]
fn page_commands_are_ignored_with_a_single_page() {
    // Manual: "If there is only one page, then the terminal ignores NP."
    let t = term("\x1b[42t\x1b[5;5H\x1b[U");
    assert_eq!(t.page_info(), (1, 1));
    assert_eq!(t.cursor(), (4, 4));
}

// ---- DECCARA / DECRARA / DECSACE -------------------------------------------

#[test]
fn deccara_sets_and_clears_attributes_in_a_rectangle() {
    // Manual, DECCARA: rectangular extent with DECSACE 2.
    let mut t = term("\x1b[2*x\x1b[2;2;3;4;1;4$r");
    assert!(t.cell(1, 1).attr.has(Attr::BOLD) && t.cell(1, 1).attr.has(Attr::UNDERLINE));
    assert!(t.cell(2, 3).attr.has(Attr::BOLD));
    assert!(!t.cell(1, 4).attr.has(Attr::BOLD));
    assert!(!t.cell(0, 1).attr.has(Attr::BOLD));
    t.feed(b"\x1b[2;2;3;4;22$r");
    assert!(!t.cell(1, 1).attr.has(Attr::BOLD) && t.cell(1, 1).attr.has(Attr::UNDERLINE));
    t.feed(b"\x1b[2;2;3;4;0$r");
    assert_eq!(t.cell(1, 1).attr, Attr::default());
    assert_eq!(t.cursor(), (0, 0), "DECCARA does not move the cursor");
}

#[test]
fn deccara_stream_extent_covers_whole_lines_between() {
    // Manual, DECSACE 0/1: the stream runs from the first to the second position.
    let t = term("\x1b[2;4;4;2;1$r");
    assert!(!t.cell(1, 2).attr.has(Attr::BOLD));
    assert!(t.cell(1, 3).attr.has(Attr::BOLD));
    assert!(t.cell(1, 79).attr.has(Attr::BOLD));
    assert!(t.cell(2, 0).attr.has(Attr::BOLD) && t.cell(2, 79).attr.has(Attr::BOLD));
    assert!(t.cell(3, 1).attr.has(Attr::BOLD));
    assert!(!t.cell(3, 2).attr.has(Attr::BOLD));
}

#[test]
fn decrara_reverses_attributes() {
    // Manual, DECRARA: Ps 0 reverses all of bold/underline/blink/negative.
    let mut t = term("\x1b[2*x\x1b[1;1;1;3;1$r\x1b[1;1;1;3;0$t");
    assert!(!t.cell(0, 0).attr.has(Attr::BOLD));
    t.feed(b"\x1b[1;1;1;3;1;4$t");
    // After the first two steps: underline, blink and negative are on, bold is off.
    assert!(t.cell(0, 0).attr.has(Attr::BOLD) && !t.cell(0, 0).attr.has(Attr::UNDERLINE));
    t.feed(b"\x1b[1;1;1;3;0$t");
    assert!(!t.cell(0, 0).attr.has(Attr::BOLD) && t.cell(0, 0).attr.has(Attr::UNDERLINE));
    assert!(!t.cell(0, 0).attr.has(Attr::BLINK) && !t.cell(0, 0).attr.has(Attr::REVERSE));
}

// ---- status line and titles ------------------------------------------------

#[test]
fn host_writable_status_line() {
    // Manual, DECSSDT/DECSASD.
    let mut t = term("\x1b[2$~\x1b[1$}status\x1b[0$}main");
    assert_eq!(t.status_line_text(), "status");
    assert_eq!(t.line_text(0), "main");
    assert!(!t.status_line_active());
    // Only column positioning works in the status line; the main cursor is untouched.
    t.feed(b"\x1b[5;5H\x1b[1$}\x1b[3;9H\x1b[Kx\x1b[0$}");
    assert_eq!(t.cursor(), (4, 4));
    assert_eq!(t.status_line_text(), "status  x");
    // Changing the type to none and back empties the line.
    t.feed(b"\x1b[1$~\x1b[2$~");
    assert_eq!(t.status_line_text(), "");
}

#[test]
fn status_line_does_not_scroll_and_is_left_by_soft_reset() {
    let t = term("\x1b[2$~\x1b[1$}abc\n\n\x1b[!p");
    assert!(!t.status_line_active());
    assert_eq!(t.status_line_text(), "abc");
    assert_eq!(t.line_text(0), "");
}

#[test]
fn window_title_and_icon_name() {
    // Manual, DECSWT (30 characters) and DECSIN (12 characters).
    let t = term("\x1b]21;my session\x1b\\\x1b]2L;a-very-long-icon-name\x1b\\");
    assert_eq!(t.window_title(), "my session");
    assert_eq!(t.icon_name(), "a-very-long-");
    let t = term(&format!("\x1b]21;{}\x07", "x".repeat(40)).replace('', "\\"));
    assert_eq!(t.window_title().len(), 30);
}

#[test]
fn an_osc_string_ended_by_bel_does_not_swallow_what_follows() {
    // cmd.exe, ConPTY, Clink and Oh My Posh set the window title this way, then print the banner and prompt.
    let t = term("\x1b]0;C:\\WINDOWS\\system32\\cmd.exe - \"clink.bat\"  inject\x07\r\nClink v1\r\nprompt ~ ");
    assert_eq!(t.line_text(0), "");
    assert_eq!(t.line_text(1), "Clink v1");
    assert_eq!(t.line_text(2), "prompt ~");
    assert_eq!(t.bell_count(), 0, "the BEL ends the string, it does not ring");
    // DECSWT works with either terminator.
    let t = term("\x1b]21;my session\x07after");
    assert_eq!(t.window_title(), "my session");
    assert_eq!(t.line_text(0), "after");
    // A BEL inside other kinds of string (DCS, APC) is not a terminator and does not ring either.
    let t = term("\x1b_a\x07b\x1b\\ok");
    assert_eq!(t.line_text(0), "ok");
}

#[allow(dead_code)]
fn _silence(t: &mut Terminal) -> String {
    reply(t)
}

// ---- character sets ----------------------------------------------------------

#[test]
fn national_replacement_sets() {
    // Manual, SCS and Table 5-14: German NRCS is final K, Swiss is =.
    let t = term("\x1b(K[\\]{|}~@A");
    assert_eq!(t.line_text(0), "ÄÖÜäöüß§A");
    let t = term("\x1b(=#_");
    assert_eq!(t.line_text(0), "ùè");
    let t = term("\x1b(Rx\x1b(Bx");
    assert_eq!(t.line_text(0), "xx");
}

#[test]
fn iso_96_character_sets_in_g2_and_gr() {
    // Manual, SCS: 96-character sets are designated into G1-G3 with - . /; Latin-2 is B.
    let t = term("\x1b.B\x1bn!");
    assert_eq!(t.line_text(0), "Ą");
    // Greek via G1 with locking shift 1R (ESC ~).
    let mut t = Terminal::new();
    t.feed(b"\x1b-F\x1b~");
    t.feed(&[0xC1]);
    assert_eq!(t.line_text(0), "Α");
}

#[test]
fn ninety_six_sets_cannot_go_into_g0() {
    let t = term("\x1b(A#");
    assert_eq!(t.line_text(0), "£", "ESC ( A is the U.K. set, not Latin-1");
}

#[test]
fn ansi_conformance_levels_set_up_g0_and_g1() {
    // Manual, ACS: levels 1 and 2 give ASCII in G0 (GL) and Latin-1 in G1 (GR).
    let mut t = term("\x1b(0\x1b)0\x1b F");
    t.feed(b"\x1b L");
    t.feed(&[0xD7]);
    t.feed(b"q");
    assert_eq!(t.line_text(0), "×q", "Latin-1 in GR, ASCII (not line drawing) in GL");
    // Level 3 changes only G0/GL.
    let t = term("\x1b(0\x1b Nq");
    assert_eq!(t.line_text(0), "q");
}

#[test]
fn user_preferred_supplemental_set() {
    // Manual, DECAUPSS / DECRQUPSS. The factory VT default character set is ISO Latin-1 (Table 2-10).
    let mut t = term("\x1b[&u");
    assert_eq!(reply(&mut t), "\x1bP0!uA\x1b\\");
    t.feed(b"\x1bP0!u%5\x1b\\\x1b[&u");
    assert_eq!(reply(&mut t), "\x1bP0!u%5\x1b\\");
    // Designating `<` now selects DEC Supplemental in G2; 0xD7 is OE.
    t.feed(b"\x1b*<\x1b}");
    t.feed(&[0xD7]);
    assert_eq!(t.line_text(0), "\u{152}");
}

#[test]
fn soft_character_set_download_and_use() {
    // Manual, DECDLD: Pfn;Pcn;Pe;Pcmw;Pss;Pu;Pcmh;Pcss f, then Dscs and sixel patterns.
    let mut t = term("\x1bP1;33;0;8;0;0;12;0{ @~~~~~~~;@\x1b\\");
    t.feed(b"\x1b) @\x0eA");
    let ch = t.cell(0, 0).ch;
    let g = t.drcs_glyph(ch).expect("loaded glyph");
    assert_eq!((g.width, g.height), (8, 12));
    assert!(g.pixel(0, 0) && g.pixel(0, 5));
    // The second character was loaded too; a third was not.
    t.feed(b"B");
    assert!(t.drcs_glyph(t.cell(0, 1).ch).is_some());
    t.feed(b"C");
    assert!(t.drcs_glyph(t.cell(0, 2).ch).is_none(), "undefined: shown as a reverse question mark");
    // No variant for 132 columns.
    t.feed(b"\x1b[?3h");
    assert!(t.drcs_glyph(ch).is_none());
}

#[test]
fn soft_set_with_illegal_parameters_is_ignored() {
    let mut t = term("\x1bP3;0;0;8;0;0;12;0{ @~\x1b\\\x1b) @\x0eA");
    assert!(t.drcs_glyph(t.cell(0, 0).ch).is_none());
    t.feed(b"\x1b[H\x1bP1;0;0;11;0;0;12;0{ @~\x1b\\\x1b) @A");
    assert!(t.drcs_glyph(t.cell(0, 0).ch).is_none());
}

// ---- programmable keys ----------------------------------------------------------

#[test]
fn decudk_defines_and_locks_keys() {
    // Manual, DECUDK: DCS 1;1;1 | 34/5052494E54 ST defines unshifted F20 as PRINT.
    let mut t = term("\x1bP1;1;1|34/5052494E54\x1b\\");
    assert_eq!(t.udk(34, 1), Some(&b"PRINT"[..]));
    assert!(t.udk_locked() == false);
    // Ps2 = 0 locks; a locked terminal ignores further definitions.
    t.feed(b"\x1bP1;0;1|11/41\x1b\\");
    assert!(t.udk_locked());
    t.feed(b"\x1bP1;1;1|12/42\x1b\\");
    assert_eq!(t.udk(12, 1), None);
    t.set_udk_locked(false);
    t.feed(b"\x1bP0;1;1|\x1b\\");
    assert_eq!(t.udk(34, 1), None, "Ps1 = 0 clears the plane first");
}

#[test]
fn decudk_stops_at_bad_hex_and_respects_the_768_byte_limit() {
    let t = term("\x1bP1;1;1|11/4142;12/4G;13/43\x1b\\");
    assert_eq!(t.udk(11, 1), Some(&b"AB"[..]));
    assert_eq!(t.udk(12, 1), None);
    assert_eq!(t.udk(13, 1), None, "a bad pair stops the load");
    let big = "41".repeat(400);
    let t = term(&format!("\x1bP1;1;1|11/{big};12/{big}\x1b\\"));
    assert!(t.udk(11, 1).is_some());
    assert!(t.udk(12, 1).is_none(), "400 + 400 bytes exceeds 768");
}

#[test]
fn decpfk_programs_keys() {
    // Manual, DECPFK: Key/Mod/Function/UDS/Direction.
    let t = term("\x1bP\"x30/2/100/6162/2;31/1/0\x1b\\");
    assert_eq!(
        t.programmed_key(30, 2),
        Some(&vt520_core::KeyAction::Uds { bytes: b"ab".to_vec(), direction: 2 })
    );
    assert_eq!(t.programmed_key(31, 1), Some(&vt520_core::KeyAction::Inoperative));
}

// ---- macros ---------------------------------------------------------------------

#[test]
fn macros_are_defined_and_invoked() {
    // Manual, DECDMAC / DECINVM / DECMSR.
    let mut t = term("\x1bP1;0;0!zhello\x1b\\\x1b[1*z");
    assert_eq!(t.line_text(0), "hello");
    // Hex encoding with the repeat introducer: !3;41; = AAA.
    t.feed(b"\x1bP2;0;1!z!3;41;42\x1b\\\x1b[2*z");
    assert_eq!(t.line_text(0), "helloAAAB");
    // An unknown id is ignored.
    t.feed(b"\x1b[9*z");
    assert_eq!(t.line_text(0), "helloAAAB");
    // Free space is reported in units of 16 bytes, rounded down.
    t.feed(b"\x1b[?62n");
    assert_eq!(reply(&mut t), "\x1b[383*{");
}

#[test]
fn a_macro_that_invokes_itself_terminates() {
    let t = term("\x1bP1;0;0!z\x1b[1*zx\x1b\\\x1b[1*z");
    assert!(t.line_text(0).len() < 100_000);
}

#[test]
fn macros_survive_soft_reset_but_not_hard_reset() {
    // Manual, DECDMAC: DECSTR has no effect on macros; RIS clears them.
    let mut t = term("\x1bP1;0;0!zhi\x1b\\\x1b[!p\x1b[1*z");
    assert_eq!(t.line_text(0), "hi");
    t.feed(b"\x1bc\x1b[1*z");
    assert_eq!(t.line_text(0), "");
}

// ---- printer ----------------------------------------------------------------------

fn printed(t: &mut Terminal) -> String {
    t.take_printer_output().iter().map(|&b| char::from(b)).collect()
}

#[test]
fn print_page_prints_the_scrolling_region_unless_extent_is_full_page() {
    // Manual, MC 0 and DECPEX: Table 2-10 makes full page the default, so select the scrolling region first.
    let mut t = term("one\r\ntwo\r\nthree\x1b[?19l\x1b[2;3r\x1b[i");
    assert_eq!(printed(&mut t), "two\r\nthree\r\n");
    t.feed(b"\x1b[?19h\x1b[i");
    let all = printed(&mut t);
    assert!(all.starts_with("one\r\ntwo\r\nthree\r\n") && all.matches("\r\n").count() == 24);
    // DECPFF adds a form feed.
    t.feed(b"\x1b[?18h\x1b[i");
    assert!(printed(&mut t).ends_with("\x0c"));
}

#[test]
fn print_cursor_line_and_composed_display() {
    let mut t = term("abc\r\ndef\x1b[?1i");
    assert_eq!(printed(&mut t), "def\r\n");
    t.feed(b"\x1b[2;3r\x1b[?19l\x1b[?10i");
    assert_eq!(printed(&mut t).matches("\r\n").count(), 24, "MC ? 10 ignores DECPEX");
}

#[test]
fn print_all_pages() {
    let mut t = term("\x1b[?11i");
    assert_eq!(printed(&mut t).matches("\r\n").count(), 72);
}

#[test]
fn autoprint_prints_a_line_when_the_cursor_leaves_it() {
    // Manual, autoprint: the line ends with CR and the LF/FF/VT that moved the cursor.
    let mut t = term("\x1b[?5ihello\r\nworld\x0b");
    assert_eq!(printed(&mut t), "hello\r\nworld\r\x0b");
    t.feed(b"\x1b[?4ix\n");
    assert_eq!(printed(&mut t), "");
    // Autowrap also moves the cursor off the line.
    let mut t = term(&format!("\x1b[?7h\x1b[?5i{}b", "a".repeat(80)));
    assert_eq!(printed(&mut t), format!("{}\r\n", "a".repeat(80)));
}

#[test]
fn printer_controller_mode_diverts_host_data() {
    // Manual, MC 5 / MC 4: data goes to the printer, except NUL, XON and XOFF and the mode sequence.
    let mut t = term("a\x1b[5ibc\x00\x11\x13\r\n\x1b[1mz\x1b[4id");
    assert_eq!(printed(&mut t), "bc\r\n\x1b[1mz");
    assert_eq!(t.line_text(0), "ad");
    assert!(!t.printer_controller_mode());
}

#[test]
fn printer_status_report() {
    // Manual, DSR ? 15: 10 ready, 11 not ready, 13 no printer.
    let mut t = term("\x1b[?15n");
    assert_eq!(reply(&mut t), "\x1b[?13n");
    t.set_printer_status(Some(true));
    t.feed(b"\x1b[?15n");
    assert_eq!(reply(&mut t), "\x1b[?10n");
    t.set_printer_status(Some(false));
    t.feed(b"\x1b[?15n");
    assert_eq!(reply(&mut t), "\x1b[?11n");
}

#[test]
fn decrqss_reports_the_newer_settings() {
    // Manual, DECRQSS table: DECSASD $}, DECSSDT $~, DECSACE *x, DECDLDA ,z.
    let mut t = term("\x1bP$q$}\x1b\\\x1bP$q$~\x1b\\\x1bP$q*x\x1b\\\x1bP$q,z\x1b\\");
    assert_eq!(reply(&mut t), "\x1bP1$r0$}\x1b\\\x1bP1$r1$~\x1b\\\x1bP1$r0*x\x1b\\\x1bP1$r2,z\x1b\\");
    t.feed(b"\x1b[2$~\x1b[1$}\x1b[2*x\x1b[1,z\x1bP$q$}\x1b\\\x1bP$q$~\x1b\\\x1bP$q*x\x1b\\\x1bP$q,z\x1b\\");
    assert_eq!(reply(&mut t), "\x1bP1$r1$}\x1b\\\x1bP1$r2$~\x1b\\\x1bP1$r2*x\x1b\\\x1bP1$r1,z\x1b\\");
}

// ---- presentation state reports ----------------------------------------------------

#[test]
fn tab_stop_report_and_restore() {
    // Manual, DECTABSR / DECRSPS: DCS 2 $ u 9/17/25... ST.
    let mut t = term("\x1b[2$w");
    assert_eq!(
        reply(&mut t),
        format!("\x1bP2$u{}\x1b\\", (1..=9).map(|i| (i * 8 + 1).to_string()).collect::<Vec<_>>().join("/"))
    );
    t.feed(b"\x1bP2$t5/20\x1b\\\x1b[2$w");
    assert_eq!(reply(&mut t), "\x1bP2$u5/20\x1b\\");
    t.feed(b"\x1b[1;1H\ta");
    assert_eq!(t.cell(0, 4).ch, 'a');
}

#[test]
fn cursor_information_report_round_trips() {
    let mut t = term("\x1b[5;7H\x1b[1;4m\x1b(0\x1b)K\x1b[?6h\x1b[2\"q\x1b[1\"q");
    t.feed(b"\x1b[1$w");
    let r = reply(&mut t);
    assert!(r.starts_with("\x1bP1$u"), "{r:?}");
    let saved = r.clone();
    // Wreck the state, restore, and ask again.
    t.feed(b"\x1b[0m\x1b(B\x1b)B\x1b[?6l\x1b[1;1H");
    let data = &saved["\x1bP1$u".len()..saved.len() - 2];
    t.feed(format!("\x1bP1$t{data}\x1b\\").as_bytes());
    t.feed(b"\x1b[1$w");
    assert_eq!(reply(&mut t), saved);
}

#[test]
fn window_resize_keeps_contents_and_follows_decolm() {
    let mut t = term("hello[3;5Hx");
    t.resize_window(100, 40);
    assert_eq!((t.cols(), t.rows()), (100, 40));
    assert_eq!(t.line_text(0), "hello");
    // The whole 100-column width is usable, and the cursor stays on screen.
    t.feed(b"[1;100Hz");
    assert_eq!(t.cell(0, 99).ch, 'z');
    t.resize_window(30, 10);
    assert_eq!((t.cols(), t.rows()), (30, 10));
    assert!(t.cursor().0 < 10 && t.cursor().1 < 30);
    // A host request for 132 columns (OpenVMS SET TERMINAL/WIDTH=132) still switches.
    t.feed(b"[?3h");
    assert_eq!(t.cols(), 132);
    t.feed(b"[?3l");
    assert_eq!(t.cols(), 80);
    // Widening exposes blank columns, not stale text.
    t.feed(b"[1;1H[2Jabc");
    t.resize_window(60, 24);
    t.resize_window(200, 24);
    assert_eq!(t.line_text(0), "abc");
}

#[test]
fn utf8_mode_decodes_text_and_keeps_ascii_charsets() {
    let mut t = Terminal::new();
    t.set_utf8(true);
    // Powerline glyph (3 bytes) and e-acute (2 bytes), split across two feeds.
    t.feed(b"a\xee\x82");
    t.feed(b"\xb6\xc3\xa9b");
    assert_eq!(t.line_text(0), "a\u{e0b6}\u{e9}b");
    // Bytes that are not UTF-8 are 8-bit text, as on the real terminal (here Latin-1).
    t.feed(b"\x1b[2J\x1b[Hcaf\xe9 \xe9t\xff\xa9x");
    assert_eq!(t.line_text(0), "caf\u{e9} \u{e9}t\u{ff}\u{a9}x");
    // A broken sequence does not swallow what follows, and valid text right after it still decodes.
    t.feed(b"\x1b[2J\x1b[H\xe9\xc3\xa9z");
    assert_eq!(t.line_text(0), "\u{e9}\u{e9}z");
    // DEC line drawing through G0 still works, and escape sequences are not disturbed.
    t.feed(b"\x1b[2J\x1b[H\x1b(0q\x1b(B\x1b[1;5Hx");
    assert_eq!(t.cell(0, 0).ch, '\u{2500}');
    assert_eq!(t.cell(0, 4).ch, 'x');
    // In 8-bit mode the same bytes are Latin-1/supplemental characters, as before.
    let mut u = Terminal::new();
    u.feed(b"\xe9");
    assert_eq!(u.line_text(0), "\u{e9}");
}

#[test]
fn vt100_line_drawing_works_in_g0_and_g1_without_any_setting() {
    // ESC ( 0 designates DEC Special Graphics in G0: lqk / x x / mqj draws a box.
    let mut t = Terminal::new();
    t.feed(b"\x1b(0lqk\r\nx x\r\nmqj\x1b(B");
    assert_eq!(t.line_text(0), "\u{250c}\u{2500}\u{2510}");
    assert_eq!(t.line_text(1), "\u{2502} \u{2502}");
    assert_eq!(t.line_text(2), "\u{2514}\u{2500}\u{2518}");
    // Back to ASCII after ESC ( B.
    t.feed(b"\r\nq");
    assert_eq!(t.line_text(3), "q");
    // G1 with shift-out / shift-in, the classic VT100 way.
    let mut u = Terminal::new();
    u.feed(b"\x1b)0\x0eqq\x0fq");
    assert_eq!(u.line_text(0), "\u{2500}\u{2500}q");
    // The same through the 7-bit/8-bit option and with the soft-reset state.
    let mut v = Terminal::new();
    v.feed(b"\x1b[!p\x1b(0x\x1b(B");
    assert_eq!(v.line_text(0), "\u{2502}");
}

// ---- ECH in VT200 mode (seen from an OpenVMS host) -------------------------

#[test]
fn ech_works_in_vt200_mode_because_vms_hosts_use_it_there() {
    // Observed: after the VT500's DA reply, VMS sends DECSCL 62 (VT200 mode, 7-bit controls) and its
    // menu code then erases the old pop-up with ECH. The manual lists ECH as level 4 only, but hosts
    // expect it to work, so it works at level 2 and above (and still not in VT100 mode).
    let mut t = term("\x1b[62\"p\x1b F");
    t.feed(b"\x1b[1;1H| Structures   |\x1b[1;5H\x1b[6X");
    assert_eq!(t.line_text(0), "| St      es   |");
    // One column from the right edge, as the host does after backspacing over the last text.
    t.feed(b"\x1b[1;1H\x1b[0X");
    assert_eq!(t.cell(0, 0).ch, ' ');
    let mut vt100 = term("\x1b[61\"pabc\x1b[1;1H\x1b[2X");
    assert_eq!(vt100.line_text(0), "abc", "VT100 mode has no ECH");
    let _ = reply(&mut vt100);
}
