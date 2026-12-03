//! Headless host for conformance harnesses (esctest and similar).
//!
//! Reads host-to-terminal bytes on stdin, runs them through the VT520 core, and writes
//! the terminal's replies to stdout. It also answers the xterm window-size queries that
//! esctest uses to learn the screen size. Those are not VT520 functions, so they are
//! handled here and never reach the core (the core would read `CSI 18 t` as DECSLPP).
//!
//! Debugging aid: the private string `ESC _ vt520-dump ESC \` writes the screen to stderr.

use std::io::{Read, Write};

use vt520_core::Terminal;

/// Strips xterm window operations (`CSI Ps ; ... t` with Ps in 8, 18, 19, 22, 23) from the
/// stream, answering the report requests, and forwards everything else.
struct Filter {
    pending: Vec<u8>,
}

enum Item {
    Forward(Vec<u8>),
    WinOp(Vec<u16>),
}

impl Filter {
    fn new() -> Self {
        Filter { pending: Vec::new() }
    }

    fn push(&mut self, data: &[u8]) -> Vec<Item> {
        let mut items = Vec::new();
        let mut fwd = Vec::new();
        for &b in data {
            if self.pending.is_empty() {
                if b == 0x1b {
                    self.pending.push(b);
                } else {
                    fwd.push(b);
                }
                continue;
            }
            self.pending.push(b);
            let n = self.pending.len();
            let keep = match n {
                2 => b == b'[',
                _ => b.is_ascii_digit() || b == b';',
            };
            if keep {
                continue;
            }
            // Sequence ended (final byte) or turned out not to be CSI.
            let seq = std::mem::take(&mut self.pending);
            if n > 2 && seq[1] == b'[' && b == b't' {
                let params: Vec<u16> = std::str::from_utf8(&seq[2..n - 1])
                    .unwrap_or("")
                    .split(';')
                    .map(|s| s.parse().unwrap_or(0))
                    .collect();
                if matches!(params.first(), Some(8 | 18 | 19 | 22 | 23)) {
                    if !fwd.is_empty() {
                        items.push(Item::Forward(std::mem::take(&mut fwd)));
                    }
                    items.push(Item::WinOp(params));
                    continue;
                }
            }
            fwd.extend_from_slice(&seq);
        }
        if !fwd.is_empty() {
            items.push(Item::Forward(fwd));
        }
        items
    }
}

fn main() {
    let mut term = Terminal::new();
    let mut filter = Filter::new();
    let stdin = std::io::stdin();
    let mut stdin = stdin.lock();
    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    let mut buf = [0u8; 4096];
    loop {
        let n = match stdin.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let mut reply: Vec<u8> = Vec::new();
        for item in filter.push(&buf[..n]) {
            match item {
                Item::Forward(bytes) => {
                    // Debug dump request.
                    if let Some(pos) = find(&bytes, b"\x1b_vt520-dump\x1b\\") {
                        term.feed(&bytes[..pos]);
                        eprintln!("--- screen ({}x{}), cursor {:?} ---\n{}", term.cols(), term.rows(), term.cursor(), term.text());
                        term.feed(&bytes[pos + 14..]);
                    } else {
                        term.feed(&bytes);
                    }
                    reply.extend(term.take_output());
                }
                Item::WinOp(p) => match p[0] {
                    // Report text area / screen size in characters.
                    18 | 19 => {
                        let code = if p[0] == 18 { 8 } else { 9 };
                        reply.extend(format!("\x1b[{};{};{}t", code, term.rows(), term.cols()).into_bytes());
                    }
                    // Resize, title stack: not VT520 functions; ignored.
                    _ => {}
                },
            }
        }
        if !reply.is_empty() {
            let _ = stdout.write_all(&reply);
            let _ = stdout.flush();
        }
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}
