//! One terminal session: a connection, the emulated terminal and its keyboard. No UI here, so the
//! behaviour can be tested without a window.

use crate::prefs::Prefs;
use crate::ssh::{Question, QuestionKind};
use crate::transport::{Connection, Event, Target};
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use vt520_core::Terminal;
#[cfg(test)]
use vt520_core::TerminalConfig;
use vt520_keyboard::{Key, KeyEvent, Keyboard, LocalFunction, Mods, Output, Style};

/// A connection being opened in this tab. What it asks (host key, password) is shown and answered in
/// the terminal itself, as PuTTY does.
struct Connecting {
    outcome: Receiver<Result<Connection, String>>,
    questions: Receiver<Question>,
    /// The question waiting for an answer, and what has been typed for it so far.
    question: Option<Question>,
    input: String,
    /// The size the host was told when the connection was started.
    size: (usize, usize),
}

pub struct Session {
    connecting: Option<Connecting>,
    pub target: Target,
    /// The saved connection this tab was opened from (0 if there is none any more), and its name,
    /// which labels the tab until the host sets a window title.
    pub profile: u64,
    pub name: String,
    /// This tab's Preferences: a copy of its connection's, kept in step by the app when they are edited.
    pub prefs: Prefs,
    /// Where the login leaves a password the user typed, until the app has looked at it (to offer to
    /// remember it). Set by the app when it starts the connection.
    pub typed: Option<Arc<Mutex<Option<String>>>>,
    pub conn: Option<Connection>,
    pub term: Terminal,
    pub keyboard: Keyboard,
    /// Why the connection ended, if it has.
    pub status: Option<String>,
    /// The host (or the shell) ended the connection, as opposed to us failing to reconnect.
    pub host_closed: bool,
    /// Enter was pressed after the connection ended and the app should open a new one (for targets
    /// that may need to ask questions, such as SSH).
    pub want_reconnect: bool,
    /// Escape was pressed after the connection ended: the app should close this tab.
    pub want_close: bool,
    /// Hold Screen: received data is queued instead of displayed.
    pub hold: bool,
    held: Vec<u8>,
    autoprint: bool,
    /// Where printer output goes (the VT520's printer port).
    pub print_file: Option<PathBuf>,
    size: (usize, usize),
    trace: Option<std::fs::File>,
    /// When the trace began: each line says how long after that it happened.
    trace_t0: Option<std::time::Instant>,
    /// Keys were sent, or data arrived, since the last frame was noted in the trace.
    pub busy_since_frame: bool,
    /// How many lines the view is scrolled back from the screen (0 shows the screen itself).
    scroll_back: usize,
    /// `Terminal::scrolled_total` when the view was last kept in step.
    seen_total: usize,
}

/// Printable rendering of terminal traffic for the trace log: control characters by name.
pub fn trace_escape(bytes: &[u8]) -> String {
    let mut s = String::new();
    for &b in bytes {
        match b {
            0x1b => s.push_str("<ESC>"),
            b'\r' => s.push_str("<CR>"),
            b'\n' => s.push_str("<LF>"),
            b'\t' => s.push_str("<TAB>"),
            0x07 => s.push_str("<BEL>"),
            0x20..=0x7e => s.push(b as char),
            _ => s.push_str(&format!("<{b:02X}>")),
        }
    }
    s
}

impl Session {
    #[cfg(test)]
    pub fn open(target: Target, config: TerminalConfig, style: Style) -> Result<Session, String> {
        let term = Terminal::with_config(config);
        let conn = Connection::open(target.clone(), term.cols() as u16, term.rows() as u16, None, "vt520")?;
        Ok(Session::with_connection(target, conn, term, style))
    }

    /// A session around a connection that is already open (the app opens connections on a
    /// background thread so the window stays alive while it waits).
    pub fn with_connection(target: Target, conn: Connection, term: Terminal, style: Style) -> Session {
        Session::build(target, Some(conn), term, style)
    }

    /// A tab that is still opening its connection (see [`Session::begin_connect`]).
    pub fn connecting(target: Target, term: Terminal, style: Style, outcome: Receiver<Result<Connection, String>>, questions: Receiver<Question>) -> Session {
        let mut s = Session::build(target, None, term, style);
        s.begin_connect(outcome, questions);
        s
    }

    fn build(target: Target, conn: Option<Connection>, term: Terminal, style: Style) -> Session {
        let size = (term.cols(), term.rows());
        Session {
            connecting: None,
            target,
            profile: 0,
            name: String::new(),
            prefs: Prefs::default(),
            typed: None,
            conn,
            term,
            keyboard: Keyboard::new(style),
            status: None,
            host_closed: false,
            want_reconnect: false,
            want_close: false,
            hold: false,
            held: Vec::new(),
            autoprint: false,
            print_file: None,
            size,
            trace: None,
            trace_t0: None,
            busy_since_frame: false,
            scroll_back: 0,
            seen_total: 0,
        }
    }

    /// Lines the view is scrolled back by (0 when it shows the screen).
    pub fn scroll_back(&self) -> usize {
        self.scroll_back
    }

    /// Scroll the view back (positive) or forward (negative) by `lines`, within the scroll-back.
    pub fn scroll_by(&mut self, lines: isize) {
        let back = self.scroll_back as isize + lines;
        self.scroll_back = back.clamp(0, self.term.history_len() as isize) as usize;
    }

    /// Scroll to an exact distance back from the screen.
    pub fn scroll_to(&mut self, back: usize) {
        self.scroll_back = back.min(self.term.history_len());
    }

    /// Show the screen again (the cursor's position) rather than the scroll-back.
    pub fn scroll_to_bottom(&mut self) {
        self.scroll_back = 0;
    }

    /// Keep a scrolled-back view on the same text while new lines arrive below it. Called every frame.
    pub fn sync_scrollback(&mut self) {
        let total = self.term.scrolled_total();
        let added = total.saturating_sub(self.seen_total);
        self.seen_total = total;
        if self.scroll_back > 0 {
            self.scroll_back += added;
        }
        self.scroll_back = self.scroll_back.min(self.term.history_len());
    }

    /// Log traffic to `path` (appending) from now on.
    pub fn start_trace(&mut self, path: &std::path::Path) {
        self.trace = std::fs::OpenOptions::new().create(true).append(true).open(path).ok();
        self.trace_t0 = Some(std::time::Instant::now());
        self.term.set_record_unhandled(self.trace.is_some());
        self.log("#", &format!("session to {}", self.target.label()));
    }

    /// A line of the trace that is neither traffic nor an ignored sequence (nothing if there is no trace).
    pub fn note(&self, text: &str) {
        self.log("#", text);
    }

    /// Whether a trace is being written.
    pub fn tracing(&self) -> bool {
        self.trace.is_some()
    }

    fn log(&self, dir: &str, text: &str) {
        if let Some(f) = &self.trace {
            let _ = writeln!(&*f, "{} {dir} {text}", self.trace_stamp());
        }
    }

    /// Milliseconds since the trace began, as `+1234ms`.
    fn trace_stamp(&self) -> String {
        format!("+{:>6}ms", self.trace_t0.map_or(0, |t| t.elapsed().as_millis()))
    }

    /// Tell the user the connection is not there and what they can do about it. When the host has
    /// just dropped the session (`clear`) the screen is cleared first so the message stands alone;
    /// the terminal also returns to its Set-Up state, as the host's modes no longer apply.
    fn ended(&mut self, text: &str, clear: bool, try_again: bool) {
        if clear {
            self.term.reset_keeping_size();
        }
        let mut chars = text.chars();
        let text: String = chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default();
        let action = if try_again { "try again" } else { "reconnect" };
        let lead = if clear { "" } else { "\r\n" };
        self.term.feed(format!("{lead}\x1b[0m{text}. Press ENTER to {action} or ESCAPE to close the tab\r\n").as_bytes());
    }

    pub fn title(&self) -> String {
        let t = self.term.window_title();
        let own = if self.name.is_empty() { self.target.label() } else { self.name.clone() };
        if self.is_connecting() {
            format!("{own} (connecting)")
        } else if t.is_empty() {
            own
        } else {
            t.to_string()
        }
    }

    pub fn connected(&self) -> bool {
        self.conn.is_some()
    }

    /// Closing this session would cut a live network connection worth asking about (SSH, Telnet).
    /// A serial port or a local shell is not: closing just releases the port or ends the shell.
    pub fn needs_close_confirmation(&self) -> bool {
        self.connected() && matches!(self.target, Target::Ssh { .. } | Target::Telnet { .. })
    }

    /// Process everything the host has sent. Returns true if the display may have changed.
    pub fn pump(&mut self) -> bool {
        let mut changed = self.poll_connecting();
        let mut closed = None;
        if let Some(conn) = &self.conn {
            while let Ok(ev) = conn.events.try_recv() {
                match ev {
                    Event::Data(d) => {
                        if self.trace.is_some() {
                            self.log("<", &trace_escape(&d));
                            self.busy_since_frame = true;
                        }
                        if self.hold {
                            self.held.extend(d);
                        } else {
                            self.term.feed(&d);
                            changed = true;
                        }
                    }
                    Event::Closed(why) => closed = Some(why),
                }
            }
        }
        if let Some(why) = closed {
            self.conn = None;
            self.ended(&why, true, false);
            self.status = Some(why);
            self.host_closed = true;
            changed = true;
        }
        changed |= self.after_feed();
        changed
    }

    /// Start opening a connection in this tab; questions are asked in the terminal.
    pub fn begin_connect(&mut self, outcome: Receiver<Result<Connection, String>>, questions: Receiver<Question>) {
        self.term.feed(format!("Connecting to {}...\r\n", self.target.label()).as_bytes());
        self.status = Some("Connecting...".into());
        self.connecting = Some(Connecting { outcome, questions, question: None, input: String::new(), size: (self.term.cols(), self.term.rows()) });
    }

    pub fn is_connecting(&self) -> bool {
        self.connecting.is_some()
    }

    /// Show a new question as a prompt, and finish when the connection is open or has failed.
    fn poll_connecting(&mut self) -> bool {
        let Some(c) = self.connecting.as_mut() else { return false };
        let mut changed = false;
        if c.question.is_none() {
            if let Ok(q) = c.questions.try_recv() {
                let text = q.text.replace('\n', "\r\n");
                let prompt = if q.kind == QuestionKind::Confirm { format!("{text} (yes/no) ") } else { format!("{text}: ") };
                self.term.feed(prompt.as_bytes());
                c.input.clear();
                c.question = Some(q);
                changed = true;
            }
        }
        let result = match c.outcome.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return changed,
            Err(TryRecvError::Disconnected) => Err("the connection attempt failed".to_string()),
        };
        let opened_at = c.size;
        self.connecting = None;
        match result {
            Ok(conn) => {
                self.attach(conn);
                // The window may have been resized while we waited; the host must know.
                let now = (self.term.cols(), self.term.rows());
                if now != opened_at {
                    if let Some(c) = &self.conn {
                        c.resize(now.0 as u16, now.1 as u16);
                    }
                }
            }
            Err(e) => {
                self.ended(&e, false, false);
                self.status = Some(e);
            }
        }
        true
    }

    /// Keys while a connection is opening: they answer its question, and Escape or Ctrl+C cancels.
    /// Returns true if the key was used.
    fn connecting_key(&mut self, ev: &KeyEvent) -> bool {
        let Some(c) = self.connecting.as_mut() else { return false };
        let cancel = ev.key == Key::Escape || (ev.mods.ctrl && matches!(ev.key, Key::Char('c' | 'C')));
        if cancel {
            match c.question.take() {
                Some(q) => {
                    let _ = q.reply.send(None);
                    self.term.feed(b"^C\r\n");
                }
                None => {
                    self.connecting = None;
                    self.ended("cancelled", false, false);
                    self.status = Some("cancelled".into());
                }
            }
            return true;
        }
        let Some(kind) = c.question.as_ref().map(|q| q.kind) else { return false };
        match ev.key {
            Key::Enter => {
                let typed = std::mem::take(&mut c.input);
                self.term.feed(b"\r\n");
                let answer = match kind {
                    QuestionKind::Confirm => matches!(typed.trim().to_ascii_lowercase().as_str(), "y" | "yes").then(String::new),
                    _ => Some(typed),
                };
                if let Some(q) = c.question.take() {
                    let _ = q.reply.send(answer);
                }
            }
            Key::Backspace => {
                if c.input.pop().is_some() && kind != QuestionKind::Secret {
                    self.term.feed(b"\x08 \x08");
                }
            }
            _ if !ev.mods.ctrl && !ev.mods.alt => {
                if let Some(t) = &ev.text {
                    self.type_answer(t);
                }
            }
            _ => {}
        }
        true
    }

    /// Add typed or pasted text to the answer, echoing it unless it is secret.
    fn type_answer(&mut self, text: &str) {
        let Some(c) = self.connecting.as_mut() else { return };
        let Some(kind) = c.question.as_ref().map(|q| q.kind) else { return };
        for ch in text.chars().take_while(|ch| *ch != '\r' && *ch != '\n').filter(|ch| !ch.is_control()) {
            c.input.push(ch);
            if kind != QuestionKind::Secret {
                self.term.feed(ch.to_string().as_bytes());
            }
        }
    }

    /// Send what the terminal wants to say (reports, answerback), forward printer output, follow
    /// size changes (80/132 columns, lines per page).
    fn after_feed(&mut self) -> bool {
        let out = self.term.take_output();
        if !out.is_empty() {
            self.send(out);
        }
        // Sequences the terminal ignored: a query among them is one the host waits for in vain.
        if self.trace.is_some() {
            for seq in self.term.take_unhandled() {
                self.log("!", &format!("ignored {}", trace_escape(&seq)));
            }
        }
        let printed = self.term.take_printer_output();
        if !printed.is_empty() {
            if let Some(path) = &self.print_file {
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                    let _ = f.write_all(&printed);
                }
            }
        }
        let size = (self.term.cols(), self.term.rows());
        if size != self.size {
            self.size = size;
            if let Some(c) = &self.conn {
                c.resize(size.0 as u16, size.1 as u16);
            }
            return true;
        }
        false
    }

    pub fn send(&mut self, bytes: Vec<u8>) {
        if self.trace.is_some() && !bytes.is_empty() {
            self.log(">", &trace_escape(&bytes));
            self.busy_since_frame = true;
        }
        if let Some(c) = &self.conn {
            c.send(bytes);
        }
    }

    /// Handle a key press. Local functions that need the UI (Set-Up, session switching) are returned.
    pub fn key(&mut self, ev: &KeyEvent) -> Option<LocalFunction> {
        if self.connecting_key(ev) {
            return None;
        }
        // In UTF-8 mode, text the user types goes out as UTF-8 (the keyboard tables are 8-bit).
        if self.term.utf8() && !ev.mods.ctrl && !ev.mods.alt {
            if let Some(t) = ev.text.as_deref().filter(|t| !t.is_ascii()) {
                self.send(t.as_bytes().to_vec());
                return None;
            }
        }
        // After the connection has ended, Enter starts a new one to the same target.
        if self.conn.is_none() && self.connecting.is_none() {
            match ev.key {
                Key::Enter => {
                    // The old screen goes at once; the new connection starts from a clean terminal.
                    self.start_over();
                    if matches!(self.target, Target::Ssh { .. }) {
                        self.want_reconnect = true;
                    } else {
                        self.reconnect();
                    }
                    return None;
                }
                Key::Escape => {
                    self.want_close = true;
                    return None;
                }
                _ => {}
            }
        }
        match self.keyboard.translate(ev, &self.term) {
            Output::None => None,
            Output::Send(b) => {
                self.send(b);
                None
            }
            Output::Echo(b) => {
                self.term.feed(&b);
                self.after_feed();
                None
            }
            Output::Local(f) => self.local(f),
        }
    }

    pub fn local(&mut self, f: LocalFunction) -> Option<LocalFunction> {
        match f {
            LocalFunction::Hold => self.toggle_hold(),
            LocalFunction::Break => {
                if let Some(c) = &self.conn {
                    c.send_break();
                }
            }
            LocalFunction::Disconnect => self.disconnect("disconnected"),
            LocalFunction::HardReset => {
                self.term.feed(b"\x1bc");
                self.after_feed();
            }
            LocalFunction::SendAnswerback => {
                let a = self.term.config().answerback.clone();
                self.send(a);
            }
            LocalFunction::ToggleAutoprint => {
                self.autoprint = !self.autoprint;
                self.term.feed(if self.autoprint { b"\x1b[?5i" } else { b"\x1b[?4i" });
                self.after_feed();
            }
            LocalFunction::Print | LocalFunction::PrintComposedMainDisplay => {
                self.term.feed(b"\x1b[i");
                self.after_feed();
            }
            LocalFunction::ToggleStyle => {
                self.keyboard.style = if self.keyboard.style == Style::Vt { Style::IbmPc } else { Style::Vt };
            }
            other => return Some(other),
        }
        None
    }

    pub fn toggle_hold(&mut self) {
        self.hold = !self.hold;
        if !self.hold && !self.held.is_empty() {
            let d = std::mem::take(&mut self.held);
            self.term.feed(&d);
            self.after_feed();
        }
    }

    pub fn disconnect(&mut self, why: &str) {
        if self.conn.take().is_some() {
            self.ended(why, false, false);
            self.status = Some(why.to_string());
        }
    }

    /// Clear the screen and return the terminal to its Set-Up state, ready for a new connection.
    fn start_over(&mut self) {
        self.term.reset_keeping_size();
        self.hold = false;
        self.held.clear();
    }

    /// Open a new connection to the same target.
    pub fn reconnect(&mut self) {
        let (cols, rows) = (self.term.cols() as u16, self.term.rows() as u16);
        match Connection::open(self.target.clone(), cols, rows, None, self.prefs.term_type()) {
            Ok(conn) => self.attach(conn),
            Err(e) => self.reconnect_failed(&e),
        }
    }

    /// Use a newly opened connection to carry on in this tab.
    pub fn attach(&mut self, conn: Connection) {
        self.conn = Some(conn);
        self.status = None;
        self.host_closed = false;
        self.hold = false;
        self.held.clear();
        self.log("#", "connected");
    }

    pub fn reconnect_failed(&mut self, why: &str) {
        self.ended(&format!("could not reconnect: {why}"), false, true);
    }

    /// Fit the display to the window (see `Terminal::resize_window`); the host is told.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        self.term.resize_window(cols, rows);
        self.after_feed();
    }

    /// Paste text as if typed.
    pub fn paste(&mut self, text: &str) {
        if self.connecting.as_ref().is_some_and(|c| c.question.is_some()) {
            self.type_answer(text);
            return;
        }
        if self.term.utf8() {
            self.send(text.replace("\r\n", "\r").replace('\n', "\r").into_bytes());
            return;
        }
        let mut bytes = Vec::new();
        for c in text.chars() {
            match c {
                '\n' => {}
                '\r' => bytes.push(b'\r'),
                c => {
                    let mut ev = KeyEvent::typed(c);
                    ev.mods = Mods::default();
                    if let Output::Send(b) = self.keyboard.translate(&ev, &self.term) {
                        bytes.extend(b);
                    }
                }
            }
        }
        self.send(bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;
    use std::time::{Duration, Instant};

    /// A Telnet server on loopback that sends `greeting`, then returns what the client sends.
    fn server(greeting: &'static [u8]) -> (u16, thread::JoinHandle<Vec<u8>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let h = thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            s.write_all(greeting).unwrap();
            s.set_read_timeout(Some(Duration::from_millis(800))).unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 256];
            while let Ok(n) = s.read(&mut buf) {
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
            }
            got
        });
        (port, h)
    }

    fn open(port: u16) -> Session {
        Session::open(Target::Telnet { host: "127.0.0.1".into(), port }, TerminalConfig::default(), Style::Vt).unwrap()
    }

    fn wait_for(s: &mut Session, text: &str) {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            s.pump();
            if s.term.text().contains(text) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("never saw {text:?}; screen: {:?}", s.term.line_text(0));
    }

    #[test]
    fn a_scrolled_back_view_stays_on_its_text_as_output_arrives() {
        let mut s = Session::build(Target::Telnet { host: "x".into(), port: 1 }, None, Terminal::new(), Style::Vt);
        s.term.resize_window(80, 5);
        for i in 1..=20 {
            s.term.feed(format!("line {i}\r\n").as_bytes());
        }
        s.sync_scrollback();
        assert_eq!(s.scroll_back(), 0);
        s.scroll_by(1000);
        assert_eq!(s.scroll_back(), s.term.history_len(), "no further back than the oldest line");
        s.scroll_to(4);
        s.term.feed(b"more\r\nmore\r\n");
        s.sync_scrollback();
        assert_eq!(s.scroll_back(), 6, "two new lines pushed the view back by two");
        s.scroll_by(-100);
        assert_eq!(s.scroll_back(), 0);
        // At the bottom, new output leaves the view there.
        s.term.feed(b"more\r\n");
        s.sync_scrollback();
        assert_eq!(s.scroll_back(), 0);
        s.scroll_to(3);
        s.scroll_to_bottom();
        assert_eq!(s.scroll_back(), 0);
    }

    fn type_text(s: &mut Session, text: &str) {
        for ch in text.chars() {
            s.key(&KeyEvent::typed(ch));
        }
    }

    #[test]
    fn a_connecting_tab_asks_its_questions_in_the_terminal() {
        use std::sync::mpsc;
        use tokio::sync::oneshot;
        let (port, server) = server(b"welcome");
        let (otx, orx) = mpsc::channel();
        let (qtx, qrx) = mpsc::channel();
        let term = Terminal::with_config(TerminalConfig::default());
        let mut s = Session::connecting(Target::Ssh { user: "u".into(), host: "h".into(), port: 22 }, term, Style::Vt, orx, qrx);
        assert!(s.is_connecting());
        assert!(s.term.text().contains("Connecting to ssh u@h"));

        // A host key to confirm: anything but yes is a no.
        let (reply, mut answer) = oneshot::channel();
        qtx.send(Question { text: "Unknown host\nContinue connecting?".into(), kind: QuestionKind::Confirm, reply }).unwrap();
        wait_for(&mut s, "(yes/no)");
        type_text(&mut s, "yes");
        s.key(&KeyEvent::new(Key::Enter, Mods::default()));
        assert_eq!(answer.try_recv().unwrap(), Some(String::new()));

        // A password is not echoed, and Backspace edits it.
        let (reply, mut answer) = oneshot::channel();
        qtx.send(Question { text: "Password for u@h".into(), kind: QuestionKind::Secret, reply }).unwrap();
        wait_for(&mut s, "Password for u@h:");
        type_text(&mut s, "hunterX");
        s.key(&KeyEvent::new(Key::Backspace, Mods::default()));
        s.paste("2\nignored");
        assert!(!s.term.text().contains("hunter"), "a secret is never shown");
        s.key(&KeyEvent::new(Key::Enter, Mods::default()));
        assert_eq!(answer.try_recv().unwrap(), Some("hunter2".to_string()));

        // Enter while connecting does not start another connection.
        s.key(&KeyEvent::new(Key::Enter, Mods::default()));
        assert!(!s.want_reconnect);

        // The connection opens: the tab carries on as a normal session.
        let conn = Connection::open(Target::Telnet { host: "127.0.0.1".into(), port }, 80, 24, None, "vt520").unwrap();
        s.term.feed(b"\x1b[?7h"); // a mode in effect when the connection opens
        otx.send(Ok(conn)).unwrap();
        wait_for(&mut s, "welcome");
        // Opening the connection must not reset the terminal behind the host's back (as DECSTR would).
        let row = s.term.cursor().0;
        s.term.feed(&[b'x'; 200]);
        assert!(s.term.cursor().0 >= row + 2, "autowrap is still on");
        assert!(!s.is_connecting() && s.connected() && s.status.is_none());
        drop(s);
        let _ = server.join();
    }

    #[test]
    fn a_failed_or_cancelled_attempt_leaves_a_tab_that_reconnects_on_enter() {
        use std::sync::mpsc;
        let make = || {
            let (otx, orx) = mpsc::channel();
            let (qtx, qrx) = mpsc::channel();
            let term = Terminal::with_config(TerminalConfig::default());
            (Session::connecting(Target::Ssh { user: String::new(), host: "h".into(), port: 22 }, term, Style::Vt, orx, qrx), otx, qtx)
        };
        let (mut s, otx, _q) = make();
        otx.send(Err("authentication failed".into())).unwrap();
        wait_for(&mut s, "Authentication failed. Press ENTER to reconnect or ESCAPE to close the tab");
        assert!(!s.is_connecting() && !s.connected() && !s.host_closed, "a failed attempt is not the host closing");
        s.key(&KeyEvent::new(Key::Enter, Mods::default()));
        assert!(s.want_reconnect, "SSH reconnects through the app, which can ask questions");

        let (mut s, _otx, _q) = make();
        s.key(&KeyEvent::new(Key::Escape, Mods::default()));
        assert!(s.term.text().contains("Cancelled. Press ENTER to reconnect"));
        assert!(!s.is_connecting());
    }

    #[test]
    fn host_output_reaches_the_screen_and_replies_go_back() {
        // "ESC [ c" is Primary DA; the terminal must answer it to the host.
        let (port, server) = server(b"hello\x1b[c");
        let mut s = open(port);
        wait_for(&mut s, "hello");
        s.key(&KeyEvent::typed('x'));
        thread::sleep(Duration::from_millis(300)); // let the writer thread deliver before the drop closes the socket
        drop(s);
        let got = server.join().unwrap();
        assert!(got.windows(3).any(|w| w == b"\x1b[?"), "device attributes reply: {got:?}");
        assert!(got.ends_with(b"x"), "{got:?}");
    }

    #[test]
    fn hold_screen_queues_output_until_released() {
        let (port, _server) = server(b"one");
        let mut s = open(port);
        wait_for(&mut s, "one");
        s.toggle_hold();
        assert!(s.hold);
        // Feed through the held path directly: simulate more data arriving while held.
        s.held.extend(b" two");
        assert!(!s.term.text().contains("two"));
        s.toggle_hold();
        assert!(s.term.text().contains("one two"));
    }

    #[test]
    fn enter_after_close_reconnects_to_the_same_target() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        thread::spawn(move || {
            let (mut a, _) = l.accept().unwrap();
            a.write_all(b"first").unwrap();
            drop(a); // the host hangs up
            let (mut b, _) = l.accept().unwrap();
            b.write_all(b"second").unwrap();
            thread::sleep(Duration::from_secs(2));
        });
        let mut s = open(port);
        wait_for(&mut s, "Connection closed. Press ENTER to reconnect or ESCAPE to close the tab");
        assert!(!s.term.text().contains("first"), "the host's last screen is cleared when it drops the session");
        assert!(!s.term.text().contains('['), "the message has no brackets");
        assert_eq!(s.term.cursor().0, 1, "the message is the first line on the cleared screen");
        assert!(!s.connected());
        // Other keys do nothing; Enter reconnects.
        s.key(&KeyEvent::typed('x'));
        assert!(!s.connected());
        s.key(&KeyEvent::new(Key::Enter, Mods::default()));
        assert!(!s.term.text().contains("first"), "the old screen is cleared as soon as Enter is pressed");
        assert!(s.connected());
        wait_for(&mut s, "second");
        assert!(s.status.is_none());
    }

    #[test]
    fn escape_after_the_connection_ended_asks_for_the_tab_to_close() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        thread::spawn(move || {
            let (mut a, _) = l.accept().unwrap();
            a.write_all(b"bye").unwrap();
        });
        let mut s = open(port);
        wait_for(&mut s, "Connection closed. Press ENTER to reconnect or ESCAPE to close the tab");
        assert!(!s.want_close);
        s.key(&KeyEvent::new(Key::Escape, Mods::default()));
        assert!(s.want_close && !s.want_reconnect);
    }

    #[test]
    fn a_new_connection_starts_from_the_setup_state_at_the_windows_size() {
        let (port, server) = server(b"");
        let mut s = open(port);
        s.term.resize_window(100, 30);
        s.term.feed(b"\x1b[?7h\x1b[5;5Hold screen"); // the previous host turned autowrap on, and drew
        assert!(s.term.cursor().0 > 0);
        s.start_over();
        assert!(!s.term.text().contains("old screen"));
        s.term.feed(&[b'x'; 101]);
        assert_eq!((s.term.cols(), s.term.rows()), (100, 30), "the window decides the size");
        assert_eq!(s.term.cursor().0, 0, "autowrap is back to the Set-Up value (off): the line does not wrap");
        drop(s);
        let _ = server.join();
    }

    #[test]
    fn utf8_mode_sends_typed_text_as_utf8() {
        let (port, server) = server(b"");
        let mut s = open(port);
        s.term.set_utf8(true);
        s.key(&KeyEvent::typed('\u{e9}'));
        s.key(&KeyEvent::typed('a'));
        s.paste("\u{e0b0}\n");
        thread::sleep(Duration::from_millis(300)); // let the writer thread deliver before the drop closes the socket
        drop(s);
        assert_eq!(server.join().unwrap(), "\u{e9}a\u{e0b0}\r\0".as_bytes(), "UTF-8 text, then Telnet's CR NUL");
    }

    #[test]
    fn resizing_follows_the_window_and_trace_text_is_readable() {
        let (port, _server) = server(b"x");
        let mut s = open(port);
        wait_for(&mut s, "x");
        s.resize(100, 30);
        assert_eq!((s.term.cols(), s.term.rows()), (100, 30));
        assert_eq!(trace_escape(b"\x1b[?3h\r\n\x80a"), "<ESC>[?3h<CR><LF><80>a");
    }

    /// Diagnostic, not a regression test: run with
    /// `cargo test -p vt520 local_shell_dump -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn local_shell_dump() {
        // VT520_DUMP_COMMAND and VT520_DUMP_ARGS choose another program and arguments.
        let target = Target::Local {
            command: std::env::var("VT520_DUMP_COMMAND").unwrap_or_default(),
            args: std::env::var("VT520_DUMP_ARGS").unwrap_or_default(),
            directory: std::env::var("VT520_DUMP_DIR").unwrap_or_default(),
        };
        let mut s = Session::open(target, TerminalConfig::default(), Style::IbmPc).unwrap();
        s.term.set_utf8(true);
        let log = std::env::temp_dir().join("vt520-local-trace.log");
        let _ = std::fs::remove_file(&log);
        s.start_trace(&log);
        let end = Instant::now() + Duration::from_secs(4);
        while Instant::now() < end {
            s.pump();
            thread::sleep(Duration::from_millis(20));
        }
        let rows: Vec<String> = (0..s.term.rows()).map(|r| format!("{r:2}|{}", s.term.line_text(r))).collect();
        println!("--- screen (cursor {:?}, {}x{}) ---
{}
--- trace ---
{}", s.term.cursor(), s.term.cols(), s.term.rows(), rows.join("\n"), std::fs::read_to_string(&log).unwrap_or_default());
    }

    /// Diagnostic, not a regression test (it starts a WSL distribution): run with
    /// `cargo test -p vt520 wsl_shell_dump -- --ignored --nocapture`, optionally with VT520_WSL_DISTRO,
    /// VT520_WSL_USER and VT520_WSL_DIR set.
    #[test]
    #[ignore]
    fn wsl_shell_dump() {
        let target = Target::Wsl {
            distribution: std::env::var("VT520_WSL_DISTRO").unwrap_or_default(),
            user: std::env::var("VT520_WSL_USER").unwrap_or_default(),
            directory: std::env::var("VT520_WSL_DIR").unwrap_or_default(),
        };
        let mut s = Session::open(target, TerminalConfig::default(), Style::IbmPc).unwrap();
        s.term.set_utf8(true);
        let end = Instant::now() + Duration::from_secs(12);
        let mut sent = false;
        while Instant::now() < end {
            s.pump();
            // Once something has been shown, ask the shell where it is.
            if !sent && s.term.text().trim().len() > 3 {
                s.send(b"pwd; whoami; echo distro=$WSL_DISTRO_NAME\r".to_vec());
                sent = true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let rows: Vec<String> = (0..s.term.rows()).map(|r| format!("{r:2}|{}", s.term.line_text(r))).filter(|l| l.len() > 3).collect();
        println!("--- screen ---
{}", rows.join("
"));
    }

    #[test]
    fn only_live_non_serial_sessions_need_confirmation() {
        let (port, _server) = server(b"x");
        let mut s = open(port);
        assert!(s.needs_close_confirmation());
        // The same live connection, but labelled as a serial port: never asked about.
        let telnet = s.target.clone();
        s.target = Target::Serial { port: "COM1".into(), line: crate::transport::SerialLine::default() };
        assert!(!s.needs_close_confirmation(), "serial is never asked about");
        s.target = Target::Local { command: String::new(), args: String::new(), directory: String::new() };
        assert!(!s.needs_close_confirmation(), "nor is a local shell");
        s.target = telnet;
        s.disconnect("test");
        assert!(!s.needs_close_confirmation(), "an ended session can be closed freely");
    }

    #[test]
    fn a_closed_connection_is_reported() {
        let (port, server) = server(b"bye");
        let mut s = open(port);
        wait_for(&mut s, "bye");
        let _ = server.join(); // server times out and closes
        let end = Instant::now() + Duration::from_secs(5);
        while s.connected() && Instant::now() < end {
            s.pump();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!s.connected());
        assert!(s.status.is_some());
        assert!(s.host_closed, "the app uses this to close the tab when asked to");
    }
}
