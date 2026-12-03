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
    /// A program run on a local pseudo-terminal (an empty command means the default shell).
    Local { command: String },
    Telnet { host: String, port: u16 },
    Serial { port: String, line: SerialLine },
    /// SSH, with the built-in client (see `ssh.rs`). `user` may be empty: the local user name is used.
    Ssh { user: String, host: String, port: u16 },
}

impl Target {
    pub fn label(&self) -> String {
        match self {
            Target::Local { command } if command.is_empty() => "Local shell".into(),
            Target::Local { command } => command.clone(),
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
            Target::Local { command } => {
                let mut parts = command.split_whitespace().map(String::from);
                match parts.next() {
                    Some(p) => Ok((p, parts.collect())),
                    None => Ok((String::new(), Vec::new())),
                }
            }
            _ => Err("not a PTY target".into()),
        }
    }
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
        Connection { events, writer, resizer, break_fn: None, cleanup }
    }

    /// Open a connection. `cols`/`rows` give the initial terminal size. `ask` lets the connection
    /// put questions to the user (SSH passwords and host keys).
    pub fn open(target: Target, cols: u16, rows: u16, ask: Option<Interaction>) -> Result<Connection, String> {
        match target.clone() {
            Target::Local { .. } => open_local(target, cols, rows),
            Target::Ssh { user, host, port } => crate::ssh::open(&user, &host, port, cols, rows, ask),
            Target::Telnet { host, port } => open_telnet(&host, port, cols, rows),
            Target::Serial { port, line } => open_serial(&port, line),
        }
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
                    break;
                }
                Ok(n) => {
                    let data = filter(&buf[..n]);
                    if !data.is_empty() && events.send(Event::Data(data)).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    let _ = events.send(Event::Closed(e.to_string()));
                    break;
                }
            }
        }
    });
}

fn open_local(target: Target, cols: u16, rows: u16) -> Result<Connection, String> {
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
    cmd.env("TERM", "vt520");
    let mut child = pair.slave.spawn_command(cmd).map_err(|e| e.to_string())?;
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
    });
    spawn_reader(reader, etx, |d| d.to_vec());
    let master = Mutex::new(pair.master);
    Ok(Connection {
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

fn open_telnet(host: &str, port: u16, cols: u16, rows: u16) -> Result<Connection, String> {
    let stream = connect_with_timeout(host, port)?;
    let _ = stream.set_nodelay(true);
    let filter = Arc::new(Mutex::new(TelnetFilter::new("VT520", cols, rows)));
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
    Ok(Connection {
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
        let c = Connection::open(Target::Telnet { host: "127.0.0.1".into(), port }, 80, 24, None).unwrap();
        let got = collect(&c, b"login: ");
        assert!(got.ends_with(b"login: "), "IAC sequences must be stripped: {got:?}");
        c.send(b"hi\r".to_vec());
        let seen = server.join().unwrap();
        // First the DO SGA reply, then the typed text with CR NUL.
        assert!(seen.starts_with(&[255, 253, 3]), "{seen:?}");
        assert!(seen.ends_with(b"hi\r\0"));
    }

    #[test]
    fn connection_failure_is_reported() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        assert!(Connection::open(Target::Telnet { host: "127.0.0.1".into(), port }, 80, 24, None).is_err());
    }

    #[test]
    fn an_unreachable_host_is_given_up_on_quickly() {
        // 192.0.2.0/24 is reserved for documentation: nothing answers, so the connection attempt
        // either fails at once or has to be abandoned by our own timeout.
        let start = Instant::now();
        let r = Connection::open(Target::Telnet { host: "192.0.2.1".into(), port: 23 }, 80, 24, None);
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
            assert!(Connection::open(t, 80, 24, None).is_err(), "{u:?} {h:?}");
        }
    }

    #[test]
    fn labels() {
        assert_eq!(Target::Telnet { host: "h".into(), port: 23 }.label(), "h:23");
        assert_eq!(Target::Local { command: String::new() }.label(), "Local shell");
        let line = SerialLine { baud: 19200, data_bits: 7, parity: Parity::Even, stop_bits: 2 };
        assert_eq!(Target::Serial { port: "COM3".into(), line }.label(), "COM3 19200 7E2");
        assert_eq!(Target::Serial { port: "COM1".into(), line: SerialLine::default() }.label(), "COM1 9600 8N1");
    }
}
