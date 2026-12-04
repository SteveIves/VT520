//! Optionally hand a second launch to the window that is already running (issue #15).
//!
//! The first instance listens on a loopback TCP port and writes the port and a random token to
//! `instance.json` in the config folder; only that user can read the file, so only that user's
//! launches can talk to it (other users' and sessions' instances use their own config folders). A later
//! launch reads the file, sends one line of JSON, `{"token": "...", "profile": "..."}`, and waits for
//! `ok`. If anything fails (no file, a stale file left by a crash, a hung instance) it carries on as a
//! new first instance, which rewrites the file.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// How long a second launch waits for the first to answer before giving up and opening its own window.
const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Serialize, Deserialize)]
struct Lock {
    port: u16,
    token: String,
}

/// What a second launch asked for.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Message {
    token: String,
    /// A profile id or name to connect in a new tab; none just raises the window.
    #[serde(default)]
    profile: Option<String>,
}

/// A request received from a later launch: connect this profile (if any) and raise the window.
#[derive(Debug, PartialEq)]
pub struct Request {
    pub profile: Option<String>,
}

fn lock_path(dir: &Path) -> PathBuf {
    dir.join("instance.json")
}

/// Pass this launch to a running instance. True if it took it, and this process should exit.
pub fn forward(dir: &Path, profile: Option<&str>) -> bool {
    let Ok(text) = std::fs::read_to_string(lock_path(dir)) else { return false };
    let Ok(lock) = serde_json::from_str::<Lock>(&text) else { return false };
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, lock.port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, TIMEOUT) else { return false };
    let _ = stream.set_read_timeout(Some(TIMEOUT));
    let _ = stream.set_write_timeout(Some(TIMEOUT));
    allow_foreground();
    let msg = Message { token: lock.token, profile: profile.map(str::to_string) };
    let Ok(mut line) = serde_json::to_string(&msg) else { return false };
    line.push('\n');
    if stream.write_all(line.as_bytes()).is_err() {
        return false;
    }
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).is_ok() && reply.trim() == "ok"
}

/// Let the running instance bring its window to the front: Windows only allows that to a process the
/// foreground one has said may.
#[cfg(windows)]
fn allow_foreground() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    // SAFETY: a plain call with a constant argument.
    unsafe {
        AllowSetForegroundWindow(ASFW_ANY);
    }
}

#[cfg(not(windows))]
fn allow_foreground() {}

/// Become the instance later launches talk to. Requests arrive on the returned channel, and `wake` is
/// called after each so the UI notices. None if the port or file could not be set up.
pub fn listen(dir: &Path, wake: impl Fn() + Send + 'static) -> Option<Receiver<Request>> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
    let port = listener.local_addr().ok()?.port();
    let token = new_token();
    std::fs::create_dir_all(dir).ok()?;
    std::fs::write(lock_path(dir), serde_json::to_string(&Lock { port, token: token.clone() }).ok()?).ok()?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            // One at a time, with timeouts, so a client that stalls cannot stop the others.
            serve(stream, &token, &tx, &wake);
        }
    });
    Some(rx)
}

fn serve(stream: TcpStream, token: &str, tx: &Sender<Request>, wake: &impl Fn()) {
    let _ = stream.set_read_timeout(Some(TIMEOUT));
    let _ = stream.set_write_timeout(Some(TIMEOUT));
    let mut line = String::new();
    // A request is one small line: never read more than that.
    let mut reader = BufReader::new(std::io::Read::take(&stream, 64 * 1024));
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let Ok(msg) = serde_json::from_str::<Message>(&line) else { return };
    if msg.token != token {
        return;
    }
    if tx.send(Request { profile: msg.profile }).is_ok() {
        wake();
        let _ = (&stream).write_all(b"ok\n");
    }
}

/// Forget this instance, if the file still names it, so a later launch does not try a dead port.
pub fn stop(dir: &Path) {
    let _ = std::fs::remove_file(lock_path(dir));
}

/// 128 random bits, as hex, from the standard library's randomly seeded hasher.
fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let part = || {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        h.write_u32(std::process::id());
        h.finish()
    };
    format!("{:016x}{:016x}", part(), part())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_launch_reaches_the_first_and_a_stale_file_is_ignored() {
        let dir = std::env::temp_dir().join(format!("vt520-single-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!forward(&dir, None), "no instance running");
        let rx = listen(&dir, || {}).expect("listening");
        assert!(forward(&dir, Some("3")));
        assert!(forward(&dir, None));
        assert_eq!(rx.recv_timeout(TIMEOUT).unwrap(), Request { profile: Some("3".into()) });
        assert_eq!(rx.recv_timeout(TIMEOUT).unwrap(), Request { profile: None });
        // A wrong token is not answered.
        let lock: Lock = serde_json::from_str(&std::fs::read_to_string(lock_path(&dir)).unwrap()).unwrap();
        std::fs::write(lock_path(&dir), serde_json::to_string(&Lock { port: lock.port, token: "wrong".into() }).unwrap()).unwrap();
        assert!(!forward(&dir, None));
        assert!(rx.try_recv().is_err());
        // A file naming a port nobody listens on.
        let dead = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = dead.local_addr().unwrap().port();
        drop(dead);
        std::fs::write(lock_path(&dir), serde_json::to_string(&Lock { port, token: "x".into() }).unwrap()).unwrap();
        assert!(!forward(&dir, None));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
