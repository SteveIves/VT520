//! Connections to remote targets. Each connection owns a reader thread that forwards received bytes
//! over a channel, so the UI never blocks on I/O.

use crate::ssh::Interaction;
use crate::telnet::TelnetFilter;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Parity of a serial line. The serial driver offers these three; the VT520's mark, space and
/// "unchecked" choices have no equivalent there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parity {
    None,
    Even,
    Odd,
}

/// How a serial port is configured: speed, word size, parity and stop bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SerialLine {
    pub baud: u32,
    /// 7 or 8.
    pub data_bits: u8,
    pub parity: Parity,
    /// 1 or 2.
    pub stop_bits: u8,
}

impl Default for SerialLine {
    fn default() -> Self {
        SerialLine { baud: 9600, data_bits: 8, parity: Parity::None, stop_bits: 1 }
    }
}

impl SerialLine {
    /// The usual shorthand, such as "9600 8N1".
    pub fn label(&self) -> String {
        let p = match self.parity {
            Parity::None => 'N',
            Parity::Even => 'E',
            Parity::Odd => 'O',
        };
        format!("{} {}{}{}", self.baud, self.data_bits, p, self.stop_bits)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A program run on a local pseudo-terminal (an empty command means the default shell), with
    /// `args` as its command line arguments (see [`split_command_line`]) and `directory` as the folder
    /// it starts in (see [`expand_directory`]; empty means wherever this program was started).
    Local { command: String, args: String, directory: String },
    /// A distribution of the Windows Subsystem for Linux, started with `wsl.exe` (see [`wsl_args`]). Any
    /// part may be empty: the default distribution, its default user.
    Wsl { distribution: String, user: String, directory: String },
    Telnet { host: String, port: u16 },
    Serial { port: String, line: SerialLine },
    /// SSH, with the built-in client (see `ssh.rs`). `user` may be empty: the local user name is used.
    Ssh { user: String, host: String, port: u16 },
}

impl Target {
    pub fn label(&self) -> String {
        match self {
            Target::Local { command, args, .. } => {
                let program = if command.is_empty() { "Local shell" } else { command.as_str() };
                if args.is_empty() { program.to_string() } else { format!("{program} {args}") }
            }
            Target::Wsl { distribution, user, .. } => {
                let distribution = if distribution.is_empty() { "(default distribution)" } else { distribution.as_str() };
                if user.is_empty() { distribution.to_string() } else { format!("{user}@{distribution}") }
            }
            Target::Telnet { host, port } => format!("{host}:{port}"),
            Target::Serial { port, line } => format!("{port} {}", line.label()),
            Target::Ssh { user, host, port } => {
                let who = if user.is_empty() { host.clone() } else { format!("{user}@{host}") };
                if *port == 22 { format!("ssh {who}") } else { format!("ssh {who}:{port}") }
            }
        }
    }

    /// The program and arguments that implement a local PTY target.
    fn pty_command(&self) -> Result<(String, Vec<String>), String> {
        match self {
            Target::Local { command, args, .. } => {
                let (program, mut parts) = split_program(command, &|path| std::path::Path::new(path).is_file());
                parts.extend(split_command_line(args));
                // Arguments for "the default shell" need to know which program that is.
                if program.is_empty() && !parts.is_empty() {
                    return Ok((default_shell(), parts));
                }
                Ok((program, parts))
            }
            Target::Wsl { distribution, user, directory } => Ok(("wsl.exe".to_string(), wsl_args(distribution, user, directory))),
            _ => Err("not a PTY target".into()),
        }
    }
}

/// The arguments that start a WSL distribution: `--distribution` and `--user` when given, and `--cd`
/// with the folder to start in. With none given the Linux home folder (`~`) is used, which is what opening
/// a distribution is usually meant to do; without it `wsl.exe` would start in the Windows folder this app
/// was started from.
pub fn wsl_args(distribution: &str, user: &str, directory: &str) -> Vec<String> {
    let mut args = Vec::new();
    if !distribution.is_empty() {
        args.extend(["--distribution".to_string(), distribution.to_string()]);
    }
    if !user.is_empty() {
        args.extend(["--user".to_string(), user.to_string()]);
    }
    args.extend(["--cd".to_string(), if directory.is_empty() { "~".to_string() } else { directory.to_string() }]);
    args
}

impl Target {
    /// The folder a local program starts in, if one is named.
    fn start_directory(&self) -> Option<std::path::PathBuf> {
        match self {
            Target::Local { directory, .. } => expand_directory(directory),
            _ => None,
        }
    }
}

/// The program and any arguments typed after it in the Program box. A path with spaces in it, such as
/// `C:\Program Files\Cygwin\bin\bash.exe`, needs no quotes: the longest start of the text that names an
/// existing file (`is_file`, with `.exe` added if need be on Windows) is the program, and what follows is
/// arguments. Otherwise the text is split into words as in [`split_command_line`], the first being the
/// program, which is how a bare `pwsh -NoLogo` is read. An empty text gives an empty program.
pub fn split_program(command: &str, is_file: &dyn Fn(&str) -> bool) -> (String, Vec<String>) {
    let text = command.trim();
    if !text.starts_with(['"', '\'']) {
        // The end of each word, longest candidate first. One word alone is the ordinary case below.
        let mut ends = Vec::new();
        let mut in_word = false;
        for (i, c) in text.char_indices() {
            match (in_word, c.is_whitespace()) {
                (true, true) => {
                    ends.push(i);
                    in_word = false;
                }
                (false, false) => in_word = true,
                _ => {}
            }
        }
        if in_word {
            ends.push(text.len());
        }
        for &end in ends.iter().skip(1).rev() {
            let candidate = &text[..end];
            let found = if is_file(candidate) {
                Some(candidate.to_string())
            } else if cfg!(windows) && !candidate.to_lowercase().ends_with(".exe") && is_file(&format!("{candidate}.exe")) {
                Some(format!("{candidate}.exe"))
            } else {
                None
            };
            if let Some(program) = found {
                return (program, split_command_line(&text[end..]));
            }
        }
    }
    let mut parts = split_command_line(text);
    let program = if parts.is_empty() { String::new() } else { parts.remove(0) };
    (program, parts)
}

/// A start directory as typed: surrounding quotes are dropped and a leading `~` stands for the user's home
/// folder. Empty means none. (Every program starts in the working directory it is given, which is the same
/// for `cmd.exe`, PowerShell and the rest, so this needs no shell-specific options.)
pub fn expand_directory(text: &str) -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    let text = text.trim().trim_matches('"').trim();
    if text.is_empty() {
        return None;
    }
    let home = || std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    match text.strip_prefix('~') {
        Some("") => home(),
        Some(rest) if rest.starts_with(['/', '\\']) => home().map(|h| h.join(&rest[1..])),
        _ => Some(PathBuf::from(text)),
    }
}

/// The shell started when a local profile names no program, as the system itself would choose it.
fn default_shell() -> String {
    #[cfg(windows)]
    let (variable, fallback) = ("COMSPEC", "cmd.exe");
    #[cfg(not(windows))]
    let (variable, fallback) = ("SHELL", "/bin/sh");
    std::env::var(variable).ok().filter(|s| !s.is_empty()).unwrap_or_else(|| fallback.to_string())
}

/// Split a command line into words at spaces. Double or single quotes keep spaces inside a word and are
/// not part of it (`-Command "Write-Host hi"` is two words, `""` is an empty one). Backslashes are
/// ordinary characters, so Windows paths can be written as they are.
pub fn split_command_line(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    for c in text.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            (None, c) => {
                word.push(c);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

#[derive(Debug)]
pub enum Event {
    Data(Vec<u8>),
    Closed(String),
}

pub(crate) type Resizer = Box<dyn Fn(u16, u16) + Send>;

pub struct Connection {
    pub events: Receiver<Event>,
    writer: Sender<Vec<u8>>,
    resizer: Option<Resizer>,
    break_fn: Option<Box<dyn Fn() + Send>>,
    /// Tells the host a new terminal type (Telnet only; the other transports announce it once, at the start).
    term_type_fn: Option<Box<dyn Fn(&str) -> bool + Send>>,
    /// The terminal type the host was last told.
    announced_type: String,
    /// Ends the other side when the connection is dropped (closing a tab or the window): kills the
    /// local program or ssh, or shuts the socket down, rather than leaving that to process exit.
    cleanup: Option<Box<dyn FnMut() + Send>>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(f) = self.cleanup.as_mut() {
            f();
        }
    }
}

impl Connection {
    /// Assemble a connection from its parts (used by the SSH client).
    pub(crate) fn from_parts(events: Receiver<Event>, writer: Sender<Vec<u8>>, resizer: Option<Resizer>, cleanup: Option<Box<dyn FnMut() + Send>>) -> Connection {
        Connection { events, writer, resizer, break_fn: None, term_type_fn: None, announced_type: String::new(), cleanup }
    }

    /// Open a connection. `cols`/`rows` give the initial terminal size. `ask` lets the connection
    /// put questions to the user (SSH passwords and host keys).
    pub fn open(target: Target, cols: u16, rows: u16, ask: Option<Interaction>, term_type: &str) -> Result<Connection, String> {
        let mut conn = match target.clone() {
            Target::Local { .. } => open_local(target, cols, rows, term_type),
            Target::Wsl { .. } if cfg!(windows) => open_local(target, cols, rows, term_type),
            Target::Wsl { .. } => Err("WSL is only available on Windows".into()),
            Target::Ssh { user, host, port } => crate::ssh::open(&user, &host, port, cols, rows, ask, term_type),
            Target::Telnet { host, port } => open_telnet(&host, port, cols, rows, term_type),
            // A serial line has no terminal type to tell the host.
            Target::Serial { port, line } => return open_serial(&port, line),
        }?;
        conn.announced_type = term_type.to_string();
        Ok(conn)
    }

    pub fn send(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            let _ = self.writer.send(bytes);
        }
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        if let Some(r) = &self.resizer {
            r(cols, rows);
        }
    }

    /// Send a BREAK where the transport has one (serial line break, Telnet IAC BRK).
    /// The terminal type may have changed since the host was told. `None` if it has not. Otherwise
    /// `Some(sent)`: only Telnet can tell the host again (and only if the host has asked for the type
    /// before); everything else announces it once, when connecting, so a change applies from the next
    /// connection.
    pub fn terminal_type_changed(&mut self, name: &str) -> Option<bool> {
        if self.announced_type.is_empty() || self.announced_type == name {
            return None;
        }
        self.announced_type = name.to_string();
        Some(self.term_type_fn.as_ref().is_some_and(|f| f(name)))
    }

    pub fn send_break(&self) {
        if let Some(b) = &self.break_fn {
            b();
        }
    }
}

/// Run a thread that writes queued bytes to `w` until the channel closes or a write fails.
fn spawn_writer<W: Write + Send + 'static>(mut w: W, encode: impl Fn(&[u8]) -> Vec<u8> + Send + 'static) -> Sender<Vec<u8>> {
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    thread::spawn(move || {
        while let Ok(bytes) = rx.recv() {
            if w.write_all(&encode(&bytes)).and_then(|_| w.flush()).is_err() {
                break;
            }
        }
    });
    tx
}

fn spawn_reader<R: Read + Send + 'static>(mut r: R, events: Sender<Event>, mut filter: impl FnMut(&[u8]) -> Vec<u8> + Send + 'static) {
    thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match r.read(&mut buf) {
                Ok(0) => {
                    let _ = events.send(Event::Closed("connection closed".into()));
                    crate::wake::wake();
                    break;
                }
                Ok(n) => {
                    let data = filter(&buf[..n]);
                    if !data.is_empty() {
                        if events.send(Event::Data(data)).is_err() {
                            break;
                        }
                        // The window is told at once, so an echo is drawn as soon as it arrives.
                        crate::wake::wake();
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    let _ = events.send(Event::Closed(e.to_string()));
                    crate::wake::wake();
                    break;
                }
            }
        }
    });
}

fn open_local(target: Target, cols: u16, rows: u16, term_type: &str) -> Result<Connection, String> {
    use portable_pty::{native_pty_system, CommandBuilder, PtySize};
    let size = PtySize { rows, cols, pixel_width: 0, pixel_height: 0 };
    let pair = native_pty_system().openpty(size).map_err(|e| e.to_string())?;
    let (program, args) = target.pty_command()?;
    let mut cmd = if program.is_empty() {
        CommandBuilder::new_default_prog()
    } else {
        let mut c = CommandBuilder::new(program);
        c.args(args);
        c
    };
    cmd.env("TERM", term_type);
    if let Some(dir) = target.start_directory() {
        if !dir.is_dir() {
            return Err(format!("the start directory {} does not exist", dir.display()));
        }
        cmd.cwd(dir);
    }
    let wsl = matches!(target, Target::Wsl { .. });
    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| if wsl { format!("could not start wsl.exe: {e}. Is WSL installed? (wsl --install)") } else { e.to_string() })?;
    let mut killer = child.clone_killer();
    drop(pair.slave);
    let reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
    let (etx, erx) = mpsc::channel();
    // Report the child's exit even if the PTY read does not fail promptly.
    let exit_tx = etx.clone();
    thread::spawn(move || {
        let status = child.wait();
        // Let the reader deliver the program's last output (ssh prints "Connection ... closed")
        // before the session is declared over.
        thread::sleep(std::time::Duration::from_millis(250));
        let _ = exit_tx.send(Event::Closed(match status {
            Ok(s) => format!("process exited ({s:?})"),
            Err(e) => e.to_string(),
        }));
        crate::wake::wake();
    });
    spawn_reader(reader, etx, |d| d.to_vec());
    let master = Mutex::new(pair.master);
    Ok(Connection {
        term_type_fn: None,
        announced_type: String::new(),
        cleanup: Some(Box::new(move || {
            let _ = killer.kill();
        })),
        events: erx,
        writer: spawn_writer(writer, |b| b.to_vec()),
        resizer: Some(Box::new(move |c, r| {
            if let Ok(m) = master.lock() {
                let _ = m.resize(PtySize { rows: r, cols: c, pixel_width: 0, pixel_height: 0 });
            }
        })),
        break_fn: None,
    })
}

/// How long to wait for a host to answer (name lookup and connecting together) before giving up.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// Connect, giving up after [`CONNECT_TIMEOUT`]. The operating system would wait about twenty seconds,
/// and a slow name lookup cannot be interrupted, so it runs on its own thread.
fn connect_with_timeout(host: &str, port: u16) -> Result<TcpStream, String> {
    let start = Instant::now();
    let (tx, rx) = mpsc::channel();
    let name = host.to_string();
    thread::spawn(move || {
        let _ = tx.send((name.as_str(), port).to_socket_addrs().map(|a| a.collect::<Vec<_>>()));
    });
    let timed_out = || format!("{host}:{port}: no answer after {} seconds", CONNECT_TIMEOUT.as_secs());
    let addrs = match rx.recv_timeout(CONNECT_TIMEOUT) {
        Ok(Ok(a)) => a,
        Ok(Err(e)) => return Err(format!("{host}:{port}: {e}")),
        Err(_) => return Err(timed_out()),
    };
    let mut last = None;
    for addr in addrs {
        let left = CONNECT_TIMEOUT.saturating_sub(start.elapsed());
        if left.is_zero() {
            return Err(timed_out());
        }
        match TcpStream::connect_timeout(&addr, left) {
            Ok(s) => return Ok(s),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => last = Some(timed_out()),
            Err(e) => last = Some(format!("{host}:{port}: {e}")),
        }
    }
    Err(last.unwrap_or_else(|| format!("{host}: no address found")))
}

fn open_telnet(host: &str, port: u16, cols: u16, rows: u16, term_type: &str) -> Result<Connection, String> {
    let stream = connect_with_timeout(host, port)?;
    let _ = stream.set_nodelay(true);
    let filter = Arc::new(Mutex::new(TelnetFilter::new(&term_type.to_ascii_uppercase(), cols, rows)));
    let (etx, erx) = mpsc::channel();

    // Replies to negotiation are written straight to the socket from the reader thread.
    let mut reply_stream = stream.try_clone().map_err(|e| e.to_string())?;
    let rf = Arc::clone(&filter);
    spawn_reader(stream.try_clone().map_err(|e| e.to_string())?, etx, move |bytes| {
        let (data, reply) = rf.lock().map(|mut f| f.input(bytes)).unwrap_or_default();
        if !reply.is_empty() {
            let _ = reply_stream.write_all(&reply);
        }
        data
    });

    let wf = Arc::clone(&filter);
    let writer = spawn_writer(stream.try_clone().map_err(|e| e.to_string())?, move |b| {
        wf.lock().map(|f| f.output(b)).unwrap_or_else(|_| b.to_vec())
    });

    let resize_stream = stream.try_clone().map_err(|e| e.to_string())?;
    let closer = stream.try_clone().map_err(|e| e.to_string())?;
    let zf = Arc::clone(&filter);
    let break_stream = stream;
    let type_stream = break_stream.try_clone().map_err(|e| e.to_string())?;
    let tf = Arc::clone(&filter);
    Ok(Connection {
        announced_type: String::new(),
        term_type_fn: Some(Box::new(move |name| {
            let out = tf.lock().map(|mut f| f.set_terminal_type(name)).unwrap_or_default();
            let sent = !out.is_empty();
            if sent {
                let _ = (&type_stream).write_all(&out);
            }
            sent
        })),
        cleanup: Some(Box::new(move || {
            let _ = closer.shutdown(std::net::Shutdown::Both);
        })),
        events: erx,
        writer,
        resizer: Some(Box::new(move |c, r| {
            let out = zf.lock().map(|mut f| f.resize(c, r)).unwrap_or_default();
            if !out.is_empty() {
                let _ = (&resize_stream).write_all(&out);
            }
        })),
        break_fn: Some(Box::new(move || {
            let _ = (&break_stream).write_all(&[crate::telnet::IAC, 243]); // IAC BRK
        })),
    })
}

fn open_serial(port: &str, line: SerialLine) -> Result<Connection, String> {
    let sp = serialport::new(port, line.baud)
        .data_bits(if line.data_bits == 7 { serialport::DataBits::Seven } else { serialport::DataBits::Eight })
        .parity(match line.parity {
            Parity::None => serialport::Parity::None,
            Parity::Even => serialport::Parity::Even,
            Parity::Odd => serialport::Parity::Odd,
        })
        .stop_bits(if line.stop_bits == 2 { serialport::StopBits::Two } else { serialport::StopBits::One })
        .timeout(std::time::Duration::from_millis(100))
        .open()
        .map_err(|e| format!("{port}: {e}"))?;
    let (etx, erx) = mpsc::channel();
    let reader = SerialReader(sp.try_clone().map_err(|e| e.to_string())?);
    spawn_reader(reader, etx, |d| d.to_vec());
    let writer = sp.try_clone().map_err(|e| e.to_string())?;
    let breaker = Mutex::new(sp);
    Ok(Connection {
        term_type_fn: None,
        announced_type: String::new(),
        cleanup: None,
        events: erx,
        writer: spawn_writer(writer, |b| b.to_vec()),
        resizer: None,
        break_fn: Some(Box::new(move || {
            if let Ok(p) = breaker.lock() {
                let _ = p.set_break();
                thread::sleep(std::time::Duration::from_millis(250));
                let _ = p.clear_break();
            }
        })),
    })
}

/// Serial reads time out when idle; turn that into a retry rather than an error.
struct SerialReader(Box<dyn serialport::SerialPort>);

impl Read for SerialReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            match self.0.read(buf) {
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => continue,
                other => return other,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::time::Duration;

    fn collect(c: &Connection, want: &[u8]) -> Vec<u8> {
        let mut got = Vec::new();
        while !got.windows(want.len()).any(|w| w == want) {
            match c.events.recv_timeout(Duration::from_secs(5)) {
                Ok(Event::Data(d)) => got.extend(d),
                _ => break,
            }
        }
        got
    }

    #[test]
    fn telnet_connection_negotiates_and_exchanges_data() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            // Offer SGA, then send text.
            s.write_all(&[255, 251, 3]).unwrap();
            s.write_all(b"login: ").unwrap();
            let mut buf = [0u8; 64];
            let mut got = Vec::new();
            while !got.ends_with(b"hi\r\0") {
                let n = s.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
            }
            got
        });
        let c = Connection::open(Target::Telnet { host: "127.0.0.1".into(), port }, 80, 24, None, "vt520").unwrap();
        let got = collect(&c, b"login: ");
        assert!(got.ends_with(b"login: "), "IAC sequences must be stripped: {got:?}");
        c.send(b"hi\r".to_vec());
        let seen = server.join().unwrap();
        // First the DO SGA reply, then the typed text with CR NUL.
        assert!(seen.starts_with(&[255, 253, 3]), "{seen:?}");
        assert!(seen.ends_with(b"hi\r\0"));
    }

    #[test]
    fn a_telnet_connection_tells_the_host_a_new_terminal_type() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let read_until = |s: &mut TcpStream, tail: &[u8]| {
                let (mut got, mut buf) = (Vec::new(), [0u8; 64]);
                while !got.ends_with(tail) {
                    let n = s.read(&mut buf).unwrap();
                    assert!(n > 0, "closed early: {got:?}");
                    got.extend_from_slice(&buf[..n]);
                }
                got
            };
            // Ask for the terminal type, as a Telnet host does at login.
            s.write_all(&[255, 253, 24]).unwrap();
            assert_eq!(read_until(&mut s, &[255, 251, 24]), [255, 251, 24]);
            s.write_all(&[255, 250, 24, 1, 255, 240]).unwrap();
            let first = read_until(&mut s, &[255, 240]);
            // The client announces the option again; the host asks once more.
            let again = read_until(&mut s, &[255, 251, 24]);
            s.write_all(&[255, 253, 24, 255, 250, 24, 1, 255, 240]).unwrap();
            let second = read_until(&mut s, &[255, 240]);
            (first, again, second)
        });
        let mut c = Connection::open(Target::Telnet { host: "127.0.0.1".into(), port }, 80, 24, None, "vt520").unwrap();
        // Let the first exchange finish, then change the type.
        thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(c.terminal_type_changed("vt520"), None, "unchanged");
        assert_eq!(c.terminal_type_changed("vt525"), Some(true));
        assert_eq!(c.terminal_type_changed("vt525"), None, "only once");
        let (first, again, second) = server.join().unwrap();
        assert!(first.ends_with(b"VT520\xff\xf0"), "{first:?}");
        assert_eq!(again, [255, 251, 24]);
        assert!(second.ends_with(b"VT525\xff\xf0"), "{second:?}");
    }

    #[test]
    fn only_telnet_can_send_a_terminal_type_again() {
        let mut c = Connection::from_parts(mpsc::channel().1, mpsc::channel().0, None, None);
        c.announced_type = "vt520".into();
        assert_eq!(c.terminal_type_changed("vt525"), Some(false), "applies from the next connection");
        let mut serial_like = Connection::from_parts(mpsc::channel().1, mpsc::channel().0, None, None);
        assert_eq!(serial_like.terminal_type_changed("vt525"), None, "no terminal type to tell");
    }

    #[test]
    fn connection_failure_is_reported() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        assert!(Connection::open(Target::Telnet { host: "127.0.0.1".into(), port }, 80, 24, None, "vt520").is_err());
    }

    #[test]
    fn an_unreachable_host_is_given_up_on_quickly() {
        // 192.0.2.0/24 is reserved for documentation: nothing answers, so the connection attempt
        // either fails at once or has to be abandoned by our own timeout.
        let start = Instant::now();
        let r = Connection::open(Target::Telnet { host: "192.0.2.1".into(), port: 23 }, 80, 24, None, "vt520");
        assert!(r.is_err());
        assert!(start.elapsed() < Duration::from_secs(4), "took {:?}", start.elapsed());
    }

    #[test]
    fn ssh_labels_and_validation() {
        let t = Target::Ssh { user: "bob".into(), host: "example.com".into(), port: 2222 };
        assert_eq!(t.label(), "ssh bob@example.com:2222");
        let bare = Target::Ssh { user: String::new(), host: "h".into(), port: 22 };
        assert_eq!(bare.label(), "ssh h");
        // Bad names are refused before anything is sent (and SSH needs a way to ask questions).
        for (u, h) in [("a b", "h"), ("", ""), ("", "h h")] {
            let t = Target::Ssh { user: u.into(), host: h.into(), port: 22 };
            assert!(Connection::open(t, 80, 24, None, "vt520").is_err(), "{u:?} {h:?}");
        }
    }

    #[test]
    fn command_lines_are_split_into_words_with_quotes_keeping_spaces() {
        assert_eq!(split_command_line(""), Vec::<String>::new());
        assert_eq!(split_command_line("  -NoLogo   -NoProfile "), ["-NoLogo", "-NoProfile"]);
        assert_eq!(split_command_line(r#"-Command "Write-Host hi there" -x"#), ["-Command", "Write-Host hi there", "-x"]);
        assert_eq!(split_command_line(r#""C:\Program Files\PowerShell\7\pwsh.exe" -NoLogo"#), [r"C:\Program Files\PowerShell\7\pwsh.exe", "-NoLogo"]);
        assert_eq!(split_command_line("-c 'echo \"hi\"'"), ["-c", "echo \"hi\""], "the other kind of quote is ordinary inside quotes");
        assert_eq!(split_command_line(r#"a "" b"#), ["a", "", "b"], "an empty pair of quotes is an empty argument");
        assert_eq!(split_command_line(r"C:\dir\file.exe"), [r"C:\dir\file.exe"], "backslashes are ordinary");
        assert_eq!(split_command_line(r#"--opt="a b""#), ["--opt=a b"], "quotes can start in the middle of a word");
    }

    #[test]
    fn start_directories_are_read_as_typed() {
        use std::path::PathBuf;
        assert_eq!(expand_directory(""), None);
        assert_eq!(expand_directory("   "), None);
        assert_eq!(expand_directory(r"C:\Work Files"), Some(PathBuf::from(r"C:\Work Files")));
        assert_eq!(expand_directory(r#""C:\Work Files""#), Some(PathBuf::from(r"C:\Work Files")), "quotes are dropped");
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
        if let Some(home) = home {
            assert_eq!(expand_directory("~"), Some(home.clone()));
            assert_eq!(expand_directory("~/src"), Some(home.join("src")));
            assert_eq!(expand_directory(r"~\src"), Some(home.join("src")));
        }
        assert_eq!(expand_directory("~other"), Some(PathBuf::from("~other")), "only a lone ~ is the home folder");
    }

    #[test]
    fn a_start_directory_that_does_not_exist_is_reported() {
        let target = Target::Local { command: String::new(), args: String::new(), directory: "vt520-no-such-folder-anywhere".into() };
        let e = Connection::open(target, 80, 24, None, "vt520").err().expect("it cannot start there");
        assert!(e.contains("start directory") && e.contains("vt520-no-such-folder-anywhere"), "{e}");
    }

    #[cfg(windows)]
    #[test]
    fn a_local_program_starts_in_the_start_directory() {
        let dir = std::env::temp_dir().join(format!("vt520-cwd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = Target::Local { command: "cmd.exe".into(), args: "/D /C cd".into(), directory: dir.display().to_string() };
        let c = Connection::open(target, 120, 24, None, "vt520").unwrap();
        let mut got = String::new();
        let end = Instant::now() + Duration::from_secs(10);
        while !got.contains(&format!("vt520-cwd-{}", std::process::id())) && Instant::now() < end {
            if let Ok(Event::Data(d)) = c.events.recv_timeout(Duration::from_millis(100)) {
                let text = String::from_utf8_lossy(&d);
                // Windows' console layer asks where the cursor is and waits for the answer, as a terminal would give.
                if text.contains("\x1b[6n") {
                    c.send(b"\x1b[1;1R".to_vec());
                }
                got.push_str(&text);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(got.contains(&format!("vt520-cwd-{}", std::process::id())), "cd printed {got:?}");
    }

    #[test]
    fn a_program_path_with_spaces_needs_no_quotes() {
        let files = [r"C:\Program Files\Cygwin\bin\bash.exe", r"C:\Tools\tool.exe"];
        let is_file = |p: &str| files.contains(&p);
        let split = |text: &str| split_program(text, &is_file);
        let words = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // The whole path, as typed, unquoted.
        assert_eq!(split(r"C:\Program Files\Cygwin\bin\bash.exe"), (r"C:\Program Files\Cygwin\bin\bash.exe".to_string(), vec![]));
        assert_eq!(split(r"  C:\Program Files\Cygwin\bin\bash.exe  "), (r"C:\Program Files\Cygwin\bin\bash.exe".to_string(), vec![]), "spaces round it");
        // With arguments after it.
        assert_eq!(
            split(r"C:\Program Files\Cygwin\bin\bash.exe --login -i"),
            (r"C:\Program Files\Cygwin\bin\bash.exe".to_string(), words(&["--login", "-i"]))
        );
        assert_eq!(split(r#"C:\Program Files\Cygwin\bin\bash.exe -c "echo hi""#).1, words(&["-c", "echo hi"]));
        // Quotes still work, and so do commands found on the PATH and bare names with arguments.
        assert_eq!(split(r#""C:\Program Files\Cygwin\bin\bash.exe" -l"#), (r"C:\Program Files\Cygwin\bin\bash.exe".to_string(), words(&["-l"])));
        assert_eq!(split("pwsh -NoLogo"), ("pwsh".to_string(), words(&["-NoLogo"])));
        assert_eq!(split(r"C:\Tools\tool.exe /x"), (r"C:\Tools\tool.exe".to_string(), words(&["/x"])));
        assert_eq!(split(""), (String::new(), vec![]));
        assert_eq!(split("   "), (String::new(), vec![]));
        // A path that is not there is read as words, so the error names what was typed first.
        assert_eq!(split(r"C:\Missing Dir\x.exe"), (r"C:\Missing".to_string(), words(&[r"Dir\x.exe"])));
        // Leaving off .exe works on Windows.
        if cfg!(windows) {
            assert_eq!(split(r"C:\Program Files\Cygwin\bin\bash"), (r"C:\Program Files\Cygwin\bin\bash.exe".to_string(), vec![]));
        }
    }

    #[test]
    fn a_program_with_spaces_in_its_real_path_is_found_on_disk() {
        let dir = std::env::temp_dir().join(format!("vt520 program dir {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("my tool.exe");
        std::fs::write(&file, b"").unwrap();
        let typed = format!("{} --flag", file.display());
        let (program, args) = Target::Local { command: typed, args: "-x".into(), directory: String::new() }.pty_command().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(program, file.display().to_string());
        assert_eq!(args, ["--flag", "-x"]);
    }

    #[test]
    fn wsl_is_started_with_the_distribution_user_and_folder_given() {
        let args = |d: &str, u: &str, c: &str| wsl_args(d, u, c);
        assert_eq!(args("Ubuntu", "alice", "/srv"), ["--distribution", "Ubuntu", "--user", "alice", "--cd", "/srv"]);
        assert_eq!(args("Ubuntu", "", ""), ["--distribution", "Ubuntu", "--cd", "~"], "no folder given: the Linux home");
        assert_eq!(args("", "", ""), ["--cd", "~"], "nothing given: the default distribution and user");
        assert_eq!(args("", "bob", r"C:\Work Files"), ["--user", "bob", "--cd", r"C:\Work Files"], "a folder with spaces is one argument");
        let target = Target::Wsl { distribution: "Ubuntu 22".into(), user: String::new(), directory: String::new() };
        assert_eq!(target.pty_command().unwrap(), ("wsl.exe".to_string(), vec!["--distribution".to_string(), "Ubuntu 22".to_string(), "--cd".to_string(), "~".to_string()]));
        assert!(target.start_directory().is_none(), "the folder is for wsl.exe, not for the process");
    }

    #[test]
    fn wsl_labels_say_which_distribution_and_user() {
        let wsl = |d: &str, u: &str| Target::Wsl { distribution: d.into(), user: u.into(), directory: String::new() }.label();
        assert_eq!(wsl("", ""), "(default distribution)");
        assert_eq!(wsl("Ubuntu", ""), "Ubuntu");
        assert_eq!(wsl("Ubuntu", "alice"), "alice@Ubuntu");
        assert_eq!(wsl("", "alice"), "alice@(default distribution)");
    }

    #[cfg(not(windows))]
    #[test]
    fn wsl_cannot_be_opened_away_from_windows() {
        let target = Target::Wsl { distribution: String::new(), user: String::new(), directory: String::new() };
        assert!(Connection::open(target, 80, 24, None, "vt520").err().unwrap().contains("only available on Windows"));
    }

    #[test]
    fn a_local_target_runs_the_program_with_its_arguments() {
        let local = |command: &str, args: &str| Target::Local { command: command.into(), args: args.into(), directory: String::new() }.pty_command().unwrap();
        assert_eq!(local("", ""), (String::new(), vec![]), "the default shell, started the usual way");
        assert_eq!(local("pwsh", "-NoLogo -NoProfile"), ("pwsh".to_string(), vec!["-NoLogo".to_string(), "-NoProfile".to_string()]));
        // Arguments written after the program in the Program box still work, and come first.
        assert_eq!(local("pwsh -NoLogo", "-NoProfile"), ("pwsh".to_string(), vec!["-NoLogo".to_string(), "-NoProfile".to_string()]));
        assert_eq!(local(r#""C:\Program Files\PowerShell\7\pwsh.exe""#, "-NoLogo").0, r"C:\Program Files\PowerShell\7\pwsh.exe");
        // Arguments with no program go to the default shell, which has to be named for that.
        let (program, args) = local("", "/k echo hi");
        assert!(!program.is_empty());
        assert_eq!(args, ["/k", "echo", "hi"]);
    }

    #[test]
    fn labels() {
        assert_eq!(Target::Telnet { host: "h".into(), port: 23 }.label(), "h:23");
        assert_eq!(Target::Local { command: String::new(), args: String::new(), directory: String::new() }.label(), "Local shell");
        assert_eq!(Target::Local { command: "pwsh".into(), args: "-NoLogo".into(), directory: "C:/work".into() }.label(), "pwsh -NoLogo");
        let line = SerialLine { baud: 19200, data_bits: 7, parity: Parity::Even, stop_bits: 2 };
        assert_eq!(Target::Serial { port: "COM3".into(), line }.label(), "COM3 19200 7E2");
        assert_eq!(Target::Serial { port: "COM1".into(), line: SerialLine::default() }.label(), "COM1 9600 8N1");
    }
}
