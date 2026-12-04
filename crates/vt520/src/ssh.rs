//! The built-in SSH client (russh), so no `ssh` program has to be installed.
//!
//! It shares the user's OpenSSH data: the `.ssh` folder's `known_hosts` (read, and added to when a
//! host key is accepted), `config` (host aliases, user, port, identity files) and private keys.
//!
//! A connection runs on its own thread with a small tokio runtime. Anything that needs the user
//! (confirming an unknown host key, a password, a key passphrase) is sent to the app as a
//! [`Question`] and the connection waits for the answer.

use crate::ssh_config;
use crate::transport::{Connection, Event, CONNECT_TIMEOUT};
use russh::client::{self, AuthResult, Handler, KeyboardInteractiveAuthResponse};
use russh::keys::agent::client::AgentClient;
use russh::keys::agent::AgentIdentity;
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate};
use russh::{ChannelMsg, Disconnect, MethodKind, MethodSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::sync::{mpsc as tmpsc, oneshot};
use tokio::time::timeout;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestionKind {
    /// Yes or no. Answering at all means yes.
    Confirm,
    /// Text that must not be shown as it is typed (passwords, passphrases).
    Secret,
    /// Ordinary text.
    Text,
}

/// Something the connection needs from the user. Dropping `reply` without answering cancels.
pub struct Question {
    pub text: String,
    pub kind: QuestionKind,
    pub reply: oneshot::Sender<Option<String>>,
}

/// How a connection reaches the user.
#[derive(Clone)]
pub struct Interaction {
    pub ask: Sender<Question>,
    /// Wakes the window so it notices the question.
    pub wake: Arc<dyn Fn() + Send + Sync>,
    /// The folder holding `known_hosts`, `config` and the private keys (normally `~/.ssh`).
    pub ssh_dir: PathBuf,
    /// A password the user has asked to be remembered for this profile. It is tried once, after keys,
    /// before the user is asked.
    pub password: Option<String>,
    /// Filled in when a login succeeds with a password the user typed in answer to a question, so the
    /// app can offer to remember it. Stays empty after a key login or a remembered password.
    pub typed: Arc<Mutex<Option<String>>>,
}

impl Interaction {
    async fn ask(&self, kind: QuestionKind, text: String) -> Option<String> {
        let (reply, answer) = oneshot::channel();
        self.ask.send(Question { text, kind, reply }).ok()?;
        (self.wake)();
        answer.await.ok().flatten()
    }
}

enum Cmd {
    Data(Vec<u8>),
    Resize(u16, u16),
    Close,
}

/// Open an SSH session with a shell on a pseudo-terminal. Blocks until the user is logged in.
pub fn open(user: &str, host: &str, port: u16, cols: u16, rows: u16, ia: Option<Interaction>, term_type: &str) -> Result<Connection, String> {
    let ia = ia.ok_or("SSH needs a window to ask for passwords and host keys")?;
    let bad = |v: &str| v.is_empty() || v.chars().any(|c| c.is_whitespace() || c.is_control());
    if bad(host) || (!user.is_empty() && bad(user)) {
        return Err("invalid SSH user or host name".into());
    }
    // What `~/.ssh/config` says about the name typed: a real host name, default user and port, keys.
    let config = std::fs::read_to_string(ia.ssh_dir.join("config")).unwrap_or_default();
    let home = ia.ssh_dir.parent().map(Path::to_path_buf).unwrap_or_default();
    let cfg = ssh_config::lookup(&config, host, &home);
    let host = cfg.host_name.clone().unwrap_or_else(|| host.to_string());
    let port = if port != 22 { port } else { cfg.port.unwrap_or(22) };
    let user = if !user.is_empty() { user.to_string() } else { cfg.user.clone().unwrap_or_else(local_user) };
    if user.is_empty() {
        return Err("enter a user name".into());
    }
    let mut identities = cfg.identity_files;
    for name in ["id_ed25519", "id_ecdsa", "id_rsa"] {
        let path = ia.ssh_dir.join(name);
        if !identities.contains(&path) {
            identities.push(path);
        }
    }

    let term_type = term_type.to_string();
    let (etx, erx) = mpsc::channel();
    let (wtx, wrx) = mpsc::channel::<Vec<u8>>();
    let (ctx, crx) = tmpsc::unbounded_channel::<Cmd>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();

    // Typed bytes arrive on a plain channel (like the other transports); hand them to the runtime.
    let bridge = ctx.clone();
    thread::spawn(move || {
        while let Ok(bytes) = wrx.recv() {
            if bridge.send(Cmd::Data(bytes)).is_err() {
                break;
            }
        }
    });

    thread::spawn(move || match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt.block_on(run(Login { user, host, port, identities, term_type }, cols, rows, ia, ready_tx, etx, crx)),
        Err(e) => {
            let _ = ready_tx.send(Err(e.to_string()));
        }
    });

    match ready_rx.recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(e),
        Err(_) => return Err("the SSH connection failed".into()),
    }
    let resize = ctx.clone();
    Ok(Connection::from_parts(
        erx,
        wtx,
        Some(Box::new(move |c, r| {
            let _ = resize.send(Cmd::Resize(c, r));
        })),
        Some(Box::new(move || {
            let _ = ctx.send(Cmd::Close);
        })),
    ))
}

/// Where and as whom to log in, after `~/.ssh/config` has had its say.
struct Login {
    user: String,
    host: String,
    port: u16,
    identities: Vec<PathBuf>,
    /// The terminal type for the pty request.
    term_type: String,
}

async fn run(
    login: Login,
    cols: u16,
    rows: u16,
    ia: Interaction,
    ready: Sender<Result<(), String>>,
    events: Sender<Event>,
    mut commands: tmpsc::UnboundedReceiver<Cmd>,
) {
    let (handle, mut channel) = match establish(&login, cols, rows, &ia).await {
        Ok(x) => x,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let _ = ready.send(Ok(()));
    let mut by_us = false;
    loop {
        tokio::select! {
            msg = channel.wait() => match msg {
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                    if events.send(Event::Data(data[..].to_vec())).is_err() {
                        by_us = true;
                        break;
                    }
                    // The window is told at once, so an echo is drawn as soon as it arrives.
                    crate::wake::wake();
                }
                Some(ChannelMsg::Close) | None => break,
                _ => {}
            },
            cmd = commands.recv() => match cmd {
                Some(Cmd::Data(bytes)) => {
                    if channel.data(&bytes[..]).await.is_err() {
                        break;
                    }
                }
                Some(Cmd::Resize(c, r)) => {
                    let _ = channel.window_change(u32::from(c), u32::from(r), 0, 0).await;
                }
                Some(Cmd::Close) | None => {
                    by_us = true;
                    break;
                }
            },
        }
    }
    let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
    if !by_us {
        let _ = events.send(Event::Closed("connection closed".into()));
        crate::wake::wake();
    }
}

async fn establish(login: &Login, cols: u16, rows: u16, ia: &Interaction) -> Result<(client::Handle<Client>, russh::Channel<client::Msg>), String> {
    let Login { user, host, port, identities, term_type } = login;
    let (host, port) = (host.as_str(), *port);
    let stream = tcp_connect(host, port).await?;
    let _ = stream.set_nodelay(true);
    let config = Arc::new(client::Config {
        keepalive_interval: Some(Duration::from_secs(30)),
        ..Default::default()
    });
    let failure = Arc::new(Mutex::new(None));
    let handler = Client { host: host.to_string(), port, ia: ia.clone(), failure: Arc::clone(&failure) };
    let mut handle = match client::connect_stream(config, stream, handler).await {
        Ok(h) => h,
        Err(e) => {
            let why = failure.lock().ok().and_then(|f| f.clone());
            return Err(why.unwrap_or_else(|| format!("{host}:{port}: {}", e.0)));
        }
    };
    authenticate(&mut handle, user, host, identities, ia).await?;
    let channel = handle.channel_open_session().await.map_err(|e| e.to_string())?;
    channel.request_pty(false, term_type, u32::from(cols), u32::from(rows), 0, 0, &[]).await.map_err(|e| e.to_string())?;
    channel.request_shell(true).await.map_err(|e| e.to_string())?;
    Ok((handle, channel))
}

async fn tcp_connect(host: &str, port: u16) -> Result<TcpStream, String> {
    let start = Instant::now();
    let timed_out = || format!("{host}:{port}: no answer after {} seconds", CONNECT_TIMEOUT.as_secs());
    let addrs = timeout(CONNECT_TIMEOUT, tokio::net::lookup_host((host, port)))
        .await
        .map_err(|_| timed_out())?
        .map_err(|e| format!("{host}:{port}: {e}"))?;
    let mut last = format!("{host}: no address found");
    for addr in addrs {
        let left = CONNECT_TIMEOUT.saturating_sub(start.elapsed());
        if left.is_zero() {
            return Err(timed_out());
        }
        match timeout(left, TcpStream::connect(addr)).await {
            Ok(Ok(s)) => return Ok(s),
            Ok(Err(e)) => last = format!("{host}:{port}: {e}"),
            Err(_) => last = timed_out(),
        }
    }
    Err(last)
}

/// The error type russh wants from a handler.
#[derive(Debug)]
struct SshError(String);

impl From<russh::Error> for SshError {
    fn from(e: russh::Error) -> Self {
        SshError(e.to_string())
    }
}

struct Client {
    host: String,
    port: u16,
    ia: Interaction,
    /// Why the host key was refused, for a better message than "unknown key".
    failure: Arc<Mutex<Option<String>>>,
}

enum HostKey {
    Known,
    Unknown,
    Changed(String),
}

fn check_host_key(host: &str, port: u16, key: &PublicKey, known_hosts: &Path) -> HostKey {
    match russh::keys::known_hosts::check_known_hosts_path(host, port, key, known_hosts) {
        Ok(true) => HostKey::Known,
        Err(russh::keys::Error::KeyChanged { line }) => HostKey::Changed(format!(
            "WARNING: the key of {host} has changed since it was recorded (line {line} of {}). \
             Someone may be intercepting the connection. If you expected the change, remove that line and connect again.",
            known_hosts.display()
        )),
        _ => HostKey::Unknown,
    }
}

impl Handler for Client {
    type Error = SshError;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, SshError> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            *self.failure.lock().unwrap() = Some("the host presented a certificate, which is not supported".into());
            return Ok(false);
        };
        let known_hosts = self.ia.ssh_dir.join("known_hosts");
        match check_host_key(&self.host, self.port, key, &known_hosts) {
            HostKey::Known => Ok(true),
            HostKey::Changed(why) => {
                *self.failure.lock().unwrap() = Some(why);
                Ok(false)
            }
            HostKey::Unknown => {
                let text = format!(
                    "The authenticity of {} cannot be established.\nIts {} key fingerprint is\n{}\nContinue connecting?",
                    self.host,
                    key.algorithm(),
                    key.fingerprint(HashAlg::Sha256)
                );
                if self.ia.ask(QuestionKind::Confirm, text).await.is_none() {
                    *self.failure.lock().unwrap() = Some("the host key was not accepted".into());
                    return Ok(false);
                }
                let _ = russh::keys::known_hosts::learn_known_hosts_path(&self.host, self.port, key, &self.ia.ssh_dir.join("known_hosts"));
                Ok(true)
            }
        }
    }
}

fn es<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn remaining(result: &AuthResult) -> MethodSet {
    match result {
        AuthResult::Failure { remaining_methods, .. } => remaining_methods.clone(),
        AuthResult::Success => MethodSet::empty(),
    }
}

/// Log in: whatever the server accepts, in the order OpenSSH tries — agent and key files, then
/// keyboard-interactive, then password. A remembered password is tried once, before the user is
/// asked, and only after the keys; it is never sent twice, so a wrong one cannot lock the account.
async fn authenticate(handle: &mut client::Handle<Client>, user: &str, host: &str, identities: &[PathBuf], ia: &Interaction) -> Result<(), String> {
    let mut typed = None;
    let result = authenticate_with(handle, user, host, identities, ia, &mut typed).await;
    if result.is_ok() {
        if let Ok(mut slot) = ia.typed.lock() {
            *slot = typed;
        }
    }
    result
}

/// `typed` ends up holding the last password the user typed, which after a successful login is the
/// one that worked.
async fn authenticate_with(handle: &mut client::Handle<Client>, user: &str, host: &str, identities: &[PathBuf], ia: &Interaction, typed: &mut Option<String>) -> Result<(), String> {
    let first = handle.authenticate_none(user).await.map_err(es)?;
    if first.success() {
        return Ok(());
    }
    let mut methods = remaining(&first);
    if methods.contains(&MethodKind::PublicKey) {
        if agent_login(handle, user).await || key_file_login(handle, user, identities, ia).await? {
            return Ok(());
        }
    }
    let mut saved = ia.password.clone();
    if methods.contains(&MethodKind::Password) {
        if let Some(pw) = saved.take() {
            let r = handle.authenticate_password(user, pw).await.map_err(es)?;
            if r.success() {
                return Ok(());
            }
            methods = remaining(&r);
        }
    }
    for attempt in 0..3 {
        let keyboard = methods.contains(&MethodKind::KeyboardInteractive);
        let password = methods.contains(&MethodKind::Password);
        if keyboard && (attempt == 0 || !password) {
            match keyboard_interactive(handle, user, ia, &mut saved, typed).await? {
                Ok(()) => return Ok(()),
                Err(m) => methods = m,
            }
        } else if password {
            let text = format!("Password for {user}@{host}");
            let Some(pw) = ia.ask(QuestionKind::Secret, text).await else { return Err("cancelled".into()) };
            *typed = Some(pw.clone());
            let r = handle.authenticate_password(user, pw).await.map_err(es)?;
            if r.success() {
                return Ok(());
            }
            methods = remaining(&r);
        } else {
            break;
        }
    }
    Err("authentication failed".into())
}

async fn keyboard_interactive(handle: &mut client::Handle<Client>, user: &str, ia: &Interaction, saved: &mut Option<String>, typed: &mut Option<String>) -> Result<Result<(), MethodSet>, String> {
    let mut reply = handle.authenticate_keyboard_interactive_start(user, None).await.map_err(es)?;
    loop {
        match reply {
            KeyboardInteractiveAuthResponse::Success => return Ok(Ok(())),
            KeyboardInteractiveAuthResponse::Failure { remaining_methods, .. } => return Ok(Err(remaining_methods)),
            KeyboardInteractiveAuthResponse::InfoRequest { instructions, prompts, .. } => {
                let mut answers = Vec::new();
                for (i, p) in prompts.iter().enumerate() {
                    let mut text = p.prompt.trim_end().to_string();
                    if i == 0 && !instructions.trim().is_empty() {
                        text = format!("{}\n{text}", instructions.trim());
                    }
                    let kind = if p.echo { QuestionKind::Text } else { QuestionKind::Secret };
                    // A prompt for the password is answered with the remembered one, once.
                    let is_password = !p.echo && p.prompt.to_lowercase().contains("password");
                    let remembered = if is_password { saved.take() } else { None };
                    answers.push(match remembered {
                        Some(pw) => pw,
                        None => {
                            let answer = ia.ask(kind, text).await.ok_or("cancelled")?;
                            if is_password {
                                *typed = Some(answer.clone());
                            }
                            answer
                        }
                    });
                }
                reply = handle.authenticate_keyboard_interactive_respond(answers).await.map_err(es)?;
            }
        }
    }
}

/// Keys held by an ssh-agent (the Windows OpenSSH agent, Pageant is not used).
async fn agent_login(handle: &mut client::Handle<Client>, user: &str) -> bool {
    #[cfg(windows)]
    let agent = AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await;
    #[cfg(not(windows))]
    let agent = AgentClient::connect_env().await;
    let Ok(mut agent) = agent else { return false };
    let Ok(identities) = agent.request_identities().await else { return false };
    for id in identities {
        let AgentIdentity::PublicKey { key, .. } = id else { continue };
        let hash = handle.best_supported_rsa_hash().await.ok().flatten().flatten();
        if let Ok(r) = handle.authenticate_publickey_with(user, key, hash, &mut agent).await {
            if r.success() {
                return true;
            }
        }
    }
    false
}

/// Private key files (those named in `~/.ssh/config`, then the usual ones), asking for a passphrase
/// when one is needed.
async fn key_file_login(handle: &mut client::Handle<Client>, user: &str, identities: &[PathBuf], ia: &Interaction) -> Result<bool, String> {
    for path in identities {
        if !path.is_file() {
            continue;
        }
        let Some(key) = load_key(path, ia).await? else { continue };
        let hash = handle.best_supported_rsa_hash().await.ok().flatten().flatten();
        let r = handle.authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(key), hash)).await.map_err(es)?;
        if r.success() {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn load_key(path: &Path, ia: &Interaction) -> Result<Option<russh::keys::PrivateKey>, String> {
    match russh::keys::load_secret_key(path, None) {
        Ok(k) => return Ok(Some(k)),
        Err(russh::keys::Error::KeyIsEncrypted) => {}
        Err(_) => return Ok(None), // not a key we can use; try the next one
    }
    for _ in 0..3 {
        let text = format!("Passphrase for {}", path.display());
        let Some(pass) = ia.ask(QuestionKind::Secret, text).await else { return Ok(None) };
        if let Ok(k) = russh::keys::load_secret_key(path, Some(&pass)) {
            return Ok(Some(k));
        }
    }
    Ok(None)
}

/// The user's `.ssh` folder, which the SSH client shares with OpenSSH, PuTTY's `plink`, git and so on.
pub fn default_ssh_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(|h| PathBuf::from(h).join(".ssh"))
}

/// The user an SSH login uses when the profile names none: what `~/.ssh/config` says for the host,
/// otherwise the local account name. Reads the config file once, so a list can ask about many hosts.
pub struct DefaultUser {
    config: String,
    home: PathBuf,
}

impl DefaultUser {
    pub fn load(ssh_dir: &Path) -> DefaultUser {
        DefaultUser {
            config: std::fs::read_to_string(ssh_dir.join("config")).unwrap_or_default(),
            home: ssh_dir.parent().map(Path::to_path_buf).unwrap_or_default(),
        }
    }

    pub fn for_host(&self, host: &str) -> String {
        ssh_config::lookup(&self.config, host, &self.home).user.unwrap_or_else(local_user)
    }
}

fn local_user() -> String {
    std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::server::{self, Auth, Msg, Server as _, Session};
    use russh::{Channel, ChannelId};
    use std::borrow::Cow;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    /// How the test server lets people in. Password "secret" always works unless `password_login`
    /// is off; a public key and keyboard-interactive are offered when asked for.
    #[derive(Clone)]
    struct TestServer {
        /// The one public key that is accepted, if keys are offered.
        key: Option<PublicKey>,
        /// Offer keyboard-interactive (one "Password: " prompt) instead of the password method.
        keyboard: bool,
        /// How many passwords, by either method, the server has been given.
        tries: Arc<AtomicUsize>,
    }

    impl TestServer {
        fn password_only() -> TestServer {
            TestServer { key: None, keyboard: false, tries: Arc::new(AtomicUsize::new(0)) }
        }
    }

    impl server::Server for TestServer {
        type Handler = TestServer;
        fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> TestServer {
            self.clone()
        }
    }

    /// A tiny SSH server: password "secret", a shell that greets and echoes, and reports the window size.
    impl server::Handler for TestServer {
        type Error = russh::Error;

        async fn auth_password(&mut self, _user: &str, password: &str) -> Result<Auth, Self::Error> {
            self.tries.fetch_add(1, Ordering::SeqCst);
            // Like OpenSSH, keep offering the password after a wrong one (russh would drop it).
            let again = Auth::Reject { proceed_with_methods: Some(MethodSet::from(&[MethodKind::Password][..])), partial_success: false };
            Ok(if password == "secret" { Auth::Accept } else { again })
        }

        async fn auth_publickey(&mut self, _user: &str, key: server::VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
            let ok = self.key.as_ref().is_some_and(|k| k.key_data() == key.public_key.key_data());
            Ok(if ok { Auth::Accept } else { Auth::reject() })
        }

        async fn auth_keyboard_interactive<'a>(&'a mut self, _user: &str, _sub: &str, response: Option<server::Response<'a>>) -> Result<Auth, Self::Error> {
            match response {
                None => Ok(Auth::Partial { name: "".into(), instructions: "".into(), prompts: Cow::Owned(vec![(Cow::Borrowed("Password: "), false)]) }),
                Some(mut answers) => {
                    self.tries.fetch_add(1, Ordering::SeqCst);
                    Ok(if answers.next().is_some_and(|a| &a[..] == b"secret") { Auth::Accept } else { Auth::reject() })
                }
            }
        }

        async fn channel_open_session(&mut self, _c: Channel<Msg>, reply: server::ChannelOpenHandle, _s: &mut Session) -> Result<(), Self::Error> {
            reply.accept().await;
            Ok(())
        }

        async fn pty_request(&mut self, c: ChannelId, term: &str, w: u32, h: u32, _: u32, _: u32, _: &[(russh::Pty, u32)], s: &mut Session) -> Result<(), Self::Error> {
            s.data(c, format!("pty {term} {w}x{h}\r\n").into_bytes())?;
            Ok(())
        }

        async fn shell_request(&mut self, c: ChannelId, s: &mut Session) -> Result<(), Self::Error> {
            s.channel_success(c)?;
            s.data(c, b"hello\r\n".to_vec())?;
            Ok(())
        }

        async fn data(&mut self, c: ChannelId, data: &[u8], s: &mut Session) -> Result<(), Self::Error> {
            if data == b"exit\r" {
                s.close(c)?;
            } else {
                s.data(c, [b"got:".as_slice(), data].concat())?;
            }
            Ok(())
        }

        async fn window_change_request(&mut self, c: ChannelId, w: u32, h: u32, _: u32, _: u32, s: &mut Session) -> Result<(), Self::Error> {
            s.data(c, format!("size {w}x{h}\r\n").into_bytes())?;
            Ok(())
        }
    }

    fn start_server() -> (tokio::runtime::Runtime, u16) {
        start_server_with(TestServer::password_only())
    }

    fn start_server_with(server: TestServer) -> (tokio::runtime::Runtime, u16) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let port = rt.block_on(async {
            let socket = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let port = socket.local_addr().unwrap().port();
            let config = server::Config {
                keys: vec![russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap()],
                methods: {
                    let mut methods = vec![if server.keyboard { MethodKind::KeyboardInteractive } else { MethodKind::Password }];
                    if server.key.is_some() {
                        methods.push(MethodKind::PublicKey);
                    }
                    MethodSet::from(&methods[..])
                },
                auth_rejection_time: Duration::from_millis(0),
                auth_rejection_time_initial: Some(Duration::from_millis(0)),
                ..Default::default()
            };
            tokio::spawn(async move {
                let mut s = server;
                let _ = s.run_on_socket(Arc::new(config), &socket).await;
            });
            port
        });
        (rt, port)
    }

    /// Answers the connection's questions: yes to host keys (if `trust`), `password` to secrets.
    /// Also returns what was asked, and a scratch folder for the known-hosts file.
    fn answerer(password: &'static str, trust: bool) -> (Interaction, Arc<Mutex<Vec<String>>>, PathBuf) {
        let (tx, rx) = mpsc::channel::<Question>();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&asked);
        thread::spawn(move || {
            while let Ok(q) = rx.recv() {
                seen.lock().unwrap().push(q.text.clone());
                let answer = match q.kind {
                    QuestionKind::Confirm => trust.then(String::new),
                    _ => Some(password.to_string()),
                };
                let _ = q.reply.send(answer);
            }
        });
        let dir = std::env::temp_dir().join(format!("vt520-ssh-{}-{}", std::process::id(), rand::random::<u32>()));
        // The scratch folder plays the part of ~/.ssh, so tests never touch the real one.
        (Interaction { ask: tx, wake: Arc::new(|| {}), ssh_dir: dir.join(".ssh"), password: None, typed: Arc::default() }, asked, dir)
    }

    fn read_until(c: &Connection, needle: &str) -> String {
        let mut got = String::new();
        let end = Instant::now() + Duration::from_secs(5);
        while !got.contains(needle) && Instant::now() < end {
            if let Ok(Event::Data(d)) = c.events.recv_timeout(Duration::from_millis(100)) {
                got.push_str(&String::from_utf8_lossy(&d));
            }
        }
        assert!(got.contains(needle), "wanted {needle:?}, got {got:?}");
        got
    }

    #[test]
    fn logs_in_with_a_password_and_exchanges_data() {
        let (_rt, port) = start_server();
        let (ia, asked, dir) = answerer("secret", true);
        let known = ia.ssh_dir.join("known_hosts");
        let c = open("steve", "127.0.0.1", port, 80, 24, Some(ia), "vt520").expect("connects");
        let first = read_until(&c, "hello");
        assert!(first.contains("pty vt520 80x24"), "{first:?}");
        c.send(b"abc".to_vec());
        read_until(&c, "got:abc");
        c.resize(100, 30);
        read_until(&c, "size 100x30");
        let asked = asked.lock().unwrap().clone();
        assert!(asked[0].contains("authenticity") && asked[0].contains("SHA256:"), "{asked:?}");
        assert!(asked[1].contains("Password for steve@127.0.0.1"), "{asked:?}");
        assert!(std::fs::read_to_string(&known).unwrap().contains("ssh-ed25519"), "the accepted key is remembered");
        // The server ends the session.
        c.send(b"exit\r".to_vec());
        let end = Instant::now() + Duration::from_secs(5);
        let mut closed = false;
        while !closed && Instant::now() < end {
            closed = matches!(c.events.recv_timeout(Duration::from_millis(100)), Ok(Event::Closed(_)));
        }
        assert!(closed, "the host closing the session is reported");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn new_key() -> russh::keys::PrivateKey {
        russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap()
    }

    /// Put `key` where the client looks for one, as ~/.ssh/id_ed25519.
    fn install_key(ia: &Interaction, key: &russh::keys::PrivateKey) {
        std::fs::create_dir_all(&ia.ssh_dir).unwrap();
        let text = key.to_openssh(russh::keys::ssh_key::LineEnding::LF).unwrap();
        std::fs::write(ia.ssh_dir.join("id_ed25519"), text.as_bytes()).unwrap();
    }

    fn password_questions(asked: &Arc<Mutex<Vec<String>>>) -> usize {
        asked.lock().unwrap().iter().filter(|t| t.contains("assword")).count()
    }

    #[test]
    fn the_default_user_is_the_config_files_or_else_the_local_one() {
        let dir = std::env::temp_dir().join(format!("vt520-ssh-user-{}", std::process::id()));
        let ssh_dir = dir.join(".ssh");
        std::fs::create_dir_all(&ssh_dir).unwrap();
        std::fs::write(ssh_dir.join("config"), "Host lab\n  User alice\n").unwrap();
        let users = DefaultUser::load(&ssh_dir);
        assert_eq!(users.for_host("lab"), "alice");
        assert_eq!(users.for_host("elsewhere"), local_user());
        assert_eq!(DefaultUser::load(&dir.join("missing")).for_host("lab"), local_user(), "no config file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// How long connecting takes with no network in the way (the handshake, key exchange and login work
    /// itself): `cargo test -p vt520 connect_time -- --ignored --nocapture`
    /// (and again with `--release`).
    #[test]
    #[ignore]
    fn connect_time() {
        let key = new_key();
        let server = TestServer { key: Some(key.public_key().clone()), ..TestServer::password_only() };
        let (_rt, port) = start_server_with(server);
        for with_key in [false, true, false, true] {
            let (mut ia, _asked, dir) = answerer("secret", true);
            ia.password = Some("secret".into());
            if with_key {
                install_key(&ia, &key);
            }
            let start = Instant::now();
            let c = open("steve", "127.0.0.1", port, 80, 24, Some(ia), "vt520").expect("connects");
            let logged_in = start.elapsed();
            read_until(&c, "hello");
            println!("{}: logged in after {:?}, first output after {:?}", if with_key { "key     " } else { "password" }, logged_in, start.elapsed());
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_key_logs_in_without_asking_for_a_password() {
        let key = new_key();
        let server = TestServer { key: Some(key.public_key().clone()), ..TestServer::password_only() };
        let tries = Arc::clone(&server.tries);
        let (_rt, port) = start_server_with(server);
        // Even a password the user asked to be remembered is not sent when a key works.
        let (mut ia, asked, dir) = answerer("secret", true);
        ia.password = Some("secret".into());
        install_key(&ia, &key);
        let c = open("steve", "127.0.0.1", port, 80, 24, Some(ia), "vt520").expect("logs in with the key");
        read_until(&c, "hello");
        assert_eq!(password_questions(&asked), 0, "{:?}", asked.lock().unwrap());
        assert_eq!(tries.load(Ordering::SeqCst), 0, "no password was sent");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_key_the_server_does_not_accept_falls_back_to_the_password() {
        let server = TestServer { key: Some(new_key().public_key().clone()), ..TestServer::password_only() };
        let tries = Arc::clone(&server.tries);
        let (_rt, port) = start_server_with(server);
        let (ia, asked, dir) = answerer("secret", true);
        install_key(&ia, &new_key());
        let c = open("steve", "127.0.0.1", port, 80, 24, Some(ia), "vt520").expect("logs in with the password");
        read_until(&c, "hello");
        assert_eq!(password_questions(&asked), 1, "{:?}", asked.lock().unwrap());
        assert_eq!(tries.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_remembered_password_is_used_without_asking() {
        let server = TestServer::password_only();
        let tries = Arc::clone(&server.tries);
        let (_rt, port) = start_server_with(server);
        let (mut ia, asked, dir) = answerer("not asked", true);
        ia.password = Some("secret".into());
        let c = open("steve", "127.0.0.1", port, 80, 24, Some(ia), "vt520").expect("logs in");
        read_until(&c, "hello");
        assert_eq!(password_questions(&asked), 0, "{:?}", asked.lock().unwrap());
        assert_eq!(tries.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_wrong_remembered_password_is_sent_once_and_then_the_user_is_asked() {
        let server = TestServer::password_only();
        let tries = Arc::clone(&server.tries);
        let (_rt, port) = start_server_with(server);
        let (mut ia, asked, dir) = answerer("secret", true);
        ia.password = Some("out of date".into());
        let c = open("steve", "127.0.0.1", port, 80, 24, Some(ia), "vt520").expect("logs in after being asked");
        read_until(&c, "hello");
        assert_eq!(password_questions(&asked), 1);
        assert_eq!(tries.load(Ordering::SeqCst), 2, "the remembered one once, then the typed one");
        let _ = std::fs::remove_dir_all(&dir);

        // Wrong and wrong again: still only one try with the remembered password.
        let server = TestServer::password_only();
        let tries = Arc::clone(&server.tries);
        let (_rt, port) = start_server_with(server);
        let (mut ia, _, dir) = answerer("also wrong", true);
        ia.password = Some("out of date".into());
        assert!(open("steve", "127.0.0.1", port, 80, 24, Some(ia), "vt520").is_err());
        assert_eq!(tries.load(Ordering::SeqCst), 4, "one remembered try and three typed ones");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_remembered_password_answers_a_keyboard_interactive_prompt() {
        let server = TestServer { keyboard: true, ..TestServer::password_only() };
        let tries = Arc::clone(&server.tries);
        let (_rt, port) = start_server_with(server);
        let (mut ia, asked, dir) = answerer("not asked", true);
        ia.password = Some("secret".into());
        let c = open("steve", "127.0.0.1", port, 80, 24, Some(ia), "vt520").expect("logs in");
        read_until(&c, "hello");
        assert_eq!(password_questions(&asked), 0, "{:?}", asked.lock().unwrap());
        assert_eq!(tries.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(&dir);

        // Without one, the prompt reaches the user.
        let server = TestServer { keyboard: true, ..TestServer::password_only() };
        let (_rt, port) = start_server_with(server);
        let (ia, asked, dir) = answerer("secret", true);
        let c = open("steve", "127.0.0.1", port, 80, 24, Some(ia), "vt520").expect("logs in");
        read_until(&c, "hello");
        assert_eq!(password_questions(&asked), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn typed(ia: &Interaction) -> Option<String> {
        ia.typed.lock().unwrap().clone()
    }

    #[test]
    fn a_password_the_user_typed_is_reported_after_a_successful_login() {
        let (_rt, port) = start_server();
        let (ia, _, dir) = answerer("secret", true);
        let c = open("steve", "127.0.0.1", port, 80, 24, Some(ia.clone()), "vt520").expect("logs in");
        read_until(&c, "hello");
        assert_eq!(typed(&ia).as_deref(), Some("secret"));
        let _ = std::fs::remove_dir_all(&dir);

        // Through keyboard-interactive too.
        let (_rt, port) = start_server_with(TestServer { keyboard: true, ..TestServer::password_only() });
        let (ia, _, dir) = answerer("secret", true);
        let c = open("steve", "127.0.0.1", port, 80, 24, Some(ia.clone()), "vt520").expect("logs in");
        read_until(&c, "hello");
        assert_eq!(typed(&ia).as_deref(), Some("secret"));
        let _ = std::fs::remove_dir_all(&dir);

        // When a remembered password has gone stale, the one typed in its place is the one reported.
        let (_rt, port) = start_server();
        let (mut ia, _, dir) = answerer("secret", true);
        ia.password = Some("out of date".into());
        let c = open("steve", "127.0.0.1", port, 80, 24, Some(ia.clone()), "vt520").expect("logs in");
        read_until(&c, "hello");
        assert_eq!(typed(&ia).as_deref(), Some("secret"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_is_reported_for_a_key_a_remembered_password_or_a_failed_login() {
        let key = new_key();
        let (_rt, port) = start_server_with(TestServer { key: Some(key.public_key().clone()), ..TestServer::password_only() });
        let (ia, _, dir) = answerer("secret", true);
        install_key(&ia, &key);
        let c = open("steve", "127.0.0.1", port, 80, 24, Some(ia.clone()), "vt520").expect("logs in with the key");
        read_until(&c, "hello");
        assert_eq!(typed(&ia), None);
        let _ = std::fs::remove_dir_all(&dir);

        let (_rt, port) = start_server();
        let (mut ia, _, dir) = answerer("not asked", true);
        ia.password = Some("secret".into());
        let c = open("steve", "127.0.0.1", port, 80, 24, Some(ia.clone()), "vt520").expect("logs in");
        read_until(&c, "hello");
        assert_eq!(typed(&ia), None, "a remembered password is not offered back");
        let _ = std::fs::remove_dir_all(&dir);

        let (ia, _, dir) = answerer("wrong", true);
        assert!(open("steve", "127.0.0.1", port, 80, 24, Some(ia.clone()), "vt520").is_err());
        assert_eq!(typed(&ia), None, "a password that did not work is not offered");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ssh_config_supplies_the_real_host_user_and_port() {
        let (_rt, port) = start_server();
        let (ia, asked, dir) = answerer("secret", true);
        std::fs::create_dir_all(&ia.ssh_dir).unwrap();
        std::fs::write(ia.ssh_dir.join("config"), format!("Host lab\n  HostName 127.0.0.1\n  User alice\n  Port {port}\n")).unwrap();
        // "lab" is only a name in the config file; the dialog's default port 22 gives way to the file's.
        let c = open("", "lab", 22, 80, 24, Some(ia), "vt520").expect("connects through the alias");
        read_until(&c, "hello");
        let asked = asked.lock().unwrap().clone();
        assert!(asked.iter().any(|t| t.contains("Password for alice@127.0.0.1")), "{asked:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_remembered_host_is_not_asked_about_again() {
        let (_rt, port) = start_server();
        let (ia, asked, dir) = answerer("secret", true);
        drop(open("u", "127.0.0.1", port, 80, 24, Some(ia.clone()), "vt520").unwrap());
        let before = asked.lock().unwrap().len();
        let c = open("u", "127.0.0.1", port, 80, 24, Some(ia), "vt520").unwrap();
        read_until(&c, "hello");
        let asked = asked.lock().unwrap().clone();
        assert!(asked[before..].iter().all(|t| !t.contains("authenticity")), "{asked:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_wrong_password_fails_and_a_refused_host_key_stops_before_login() {
        let (_rt, port) = start_server();
        let (ia, _, dir) = answerer("wrong", true);
        let err = open("u", "127.0.0.1", port, 80, 24, Some(ia), "vt520").err().expect("fails");
        assert!(err.contains("authentication failed"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);

        let (ia, asked, dir) = answerer("secret", false);
        let err = open("u", "127.0.0.1", port, 80, 24, Some(ia), "vt520").err().expect("fails");
        assert!(err.contains("not accepted"), "{err}");
        assert_eq!(asked.lock().unwrap().len(), 1, "no password was asked for");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_changed_host_key_is_refused_without_asking() {
        let (_rt, port) = start_server();
        let (ia, asked, dir) = answerer("secret", true);
        let other = russh::keys::PrivateKey::random(&mut rand::rng(), russh::keys::Algorithm::Ed25519).unwrap();
        russh::keys::known_hosts::learn_known_hosts_path("127.0.0.1", port, other.public_key(), &ia.ssh_dir.join("known_hosts")).unwrap();
        let err = open("u", "127.0.0.1", port, 80, 24, Some(ia), "vt520").err().expect("fails");
        assert!(err.contains("has changed"), "{err}");
        assert!(asked.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreachable_ssh_host_gives_up_quickly() {
        let (ia, _, dir) = answerer("x", true);
        let start = Instant::now();
        assert!(open("u", "192.0.2.1", 22, 80, 24, Some(ia), "vt520").is_err());
        assert!(start.elapsed() < Duration::from_secs(4), "took {:?}", start.elapsed());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
