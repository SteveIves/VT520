//! The Windows Subsystem for Linux: whether this computer has it, and which distributions are installed.
//! Asking means running `wsl.exe`, which can take a moment (it may start WSL's service), so it is done on
//! a thread of its own and the answer is picked up with [`Wsl::poll`].

use std::sync::mpsc::{self, Receiver};

/// What is known about WSL on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WslState {
    /// Still asking.
    Checking,
    /// Not here, and why.
    Unavailable(String),
    /// Installed. The installed distributions by name, the default one first (there may be none).
    Ready(Vec<String>),
}

pub struct Wsl {
    state: WslState,
    answer: Option<Receiver<WslState>>,
}

impl Wsl {
    /// Start finding out. On systems other than Windows the answer is no, at once.
    pub fn new() -> Wsl {
        let mut wsl = Wsl { state: WslState::Checking, answer: None };
        wsl.refresh();
        wsl
    }

    /// Ask again, for the distributions installed since.
    pub fn refresh(&mut self) {
        if !cfg!(windows) {
            self.state = WslState::Unavailable("WSL is only available on Windows".into());
            self.answer = None;
            return;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(query());
            crate::wake::wake();
        });
        self.answer = Some(rx);
        // What was known stays on show until the new answer arrives; only a first look says "checking".
    }

    /// Pick up the answer if it has arrived. True when the state changed.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.answer else { return false };
        match rx.try_recv() {
            Ok(state) => {
                let changed = state != self.state;
                self.state = state;
                self.answer = None;
                changed
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.state = WslState::Unavailable("WSL did not answer".into());
                self.answer = None;
                true
            }
        }
    }

    pub fn state(&self) -> &WslState {
        &self.state
    }

    /// Why a WSL profile cannot be made, or `None` when it can.
    pub fn why_not(&self) -> Option<String> {
        match &self.state {
            WslState::Ready(_) => None,
            WslState::Checking => Some("Checking whether WSL is installed\u{2026}".into()),
            WslState::Unavailable(why) => Some(why.clone()),
        }
    }
}

/// The names in the output of `wsl.exe --list --quiet`, one per line. WSL writes UTF-16 (little endian,
/// as a console program would not) which is told by its many zero bytes; plain text is read as well.
pub fn decode_list(bytes: &[u8]) -> Vec<String> {
    let zeros = bytes.iter().filter(|&&b| b == 0).count();
    let text = if bytes.len() >= 2 && zeros * 3 >= bytes.len() {
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    text.lines().map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}' || c == '\0')).filter(|l| !l.is_empty()).map(String::from).collect()
}

#[cfg(windows)]
fn query() -> WslState {
    let limit = std::time::Duration::from_secs(15);
    let status = run(&["--status"], limit);
    let list = run(&["--list", "--quiet"], limit);
    let names = match &list {
        Ok((true, bytes)) => decode_list(bytes),
        _ => Vec::new(),
    };
    match (&status, &list) {
        // Installed. (With no distributions, `--list` may well report failure, so the status decides.)
        (Ok((true, _)), _) => WslState::Ready(names),
        // Older versions of Windows have no `--status` but can still list.
        (_, Ok((true, _))) if !names.is_empty() => WslState::Ready(names),
        (Err(e), _) => WslState::Unavailable(format!("WSL is not available ({e}). Install it with: wsl --install")),
        _ => WslState::Unavailable("WSL is not installed on this computer. Install it with: wsl --install".into()),
    }
}

#[cfg(not(windows))]
fn query() -> WslState {
    WslState::Unavailable("WSL is only available on Windows".into())
}

/// Run `wsl.exe` with these arguments (without a console window flashing up), giving up after `limit`.
/// Gives whether it succeeded and what it printed.
#[cfg(windows)]
fn run(args: &[&str], limit: std::time::Duration) -> Result<(bool, Vec<u8>), String> {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = Command::new("wsl.exe")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdout = child.stdout.take().ok_or("no output")?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < limit => std::thread::sleep(std::time::Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("wsl.exe did not answer".into());
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    Ok((status.success(), reader.join().unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
    }

    #[test]
    fn the_list_is_read_from_wsls_utf16_output() {
        let bytes = utf16("sipdev\r\nwindev\r\nrocky95\r\n");
        assert_eq!(decode_list(&bytes), ["sipdev", "windev", "rocky95"]);
        let mut with_bom = vec![0xFF, 0xFE];
        with_bom.extend(utf16("Ubuntu-22.04\r\n\r\ndocker-desktop\r\n"));
        assert_eq!(decode_list(&with_bom), ["Ubuntu-22.04", "docker-desktop"], "a byte order mark and blank lines are skipped");
        assert_eq!(decode_list(&utf16("  padded  \r\n")), ["padded"]);
    }

    #[test]
    fn plain_text_and_nothing_are_read_too() {
        assert_eq!(decode_list(b"Ubuntu\nDebian\n"), ["Ubuntu", "Debian"]);
        assert_eq!(decode_list(b""), Vec::<String>::new());
        assert_eq!(decode_list(&utf16("\r\n")), Vec::<String>::new());
        assert_eq!(decode_list(b"x"), ["x"], "one byte cannot be UTF-16");
    }

    #[test]
    fn only_a_ready_wsl_allows_profiles() {
        let mut wsl = Wsl { state: WslState::Checking, answer: None };
        assert!(wsl.why_not().unwrap().contains("Checking"));
        wsl.state = WslState::Unavailable("not here".into());
        assert!(wsl.why_not().as_deref() == Some("not here"));
        wsl.state = WslState::Ready(vec![]);
        assert!(wsl.why_not().is_none(), "installed with no distributions is still installed");
    }

    #[cfg(not(windows))]
    #[test]
    fn it_is_unavailable_away_from_windows() {
        let wsl = Wsl::new();
        assert!(wsl.why_not().unwrap().contains("Windows"));
    }

    /// Diagnostic: `cargo test -p vt520 wsl_probe -- --ignored --nocapture` shows what this computer says.
    #[test]
    #[ignore]
    fn wsl_probe() {
        let mut wsl = Wsl::new();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while wsl.state() == &WslState::Checking && std::time::Instant::now() < end {
            wsl.poll();
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        println!("{:?}", wsl.state());
    }
}
