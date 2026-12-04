//! Saved profiles and the defaults new ones start from. (A "connection" is what is actually
//! connected: a profile is only what is needed to make one.)
//!
//! A profile is a name, what to connect to (an [`Endpoint`]), its own Set-Up values and its own
//! Preferences. Creating a profile copies the defaults, as PuTTY's "Default Settings" do; after that
//! the two are independent. The defaults themselves live in `default-settings.json` and `default-preferences.json`, the
//! profiles in `profiles.json`, which stores each profile's Set-Up as the values that differ from the
//! factory settings.

use crate::prefs::Prefs;
use crate::transport::{Parity, SerialLine, Target};
use serde::{Deserialize, Serialize};
use vt520_setup::settings::Settings;
use vt520_setup::Catalogue;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Ssh,
    Telnet,
    Serial,
    Local,
    /// A distribution of the Windows Subsystem for Linux (Windows only).
    Wsl,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Ssh, Kind::Telnet, Kind::Serial, Kind::Local, Kind::Wsl];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Ssh => "SSH",
            Kind::Telnet => "Telnet",
            Kind::Serial => "Serial",
            Kind::Local => "Local",
            Kind::Wsl => "WSL",
        }
    }
}

fn ssh_port() -> String {
    "22".into()
}

fn telnet_port() -> String {
    "23".into()
}

fn first_com_port() -> String {
    "COM1".into()
}

/// What a profile connects to. Ports are text so a half-typed value can be shown. The serial line's
/// speed, word size, parity and stop bits are not here: they are the profile's Set-Up
/// Communications values (see [`serial_line`]), so there is one place that holds them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Endpoint {
    Ssh {
        #[serde(default)]
        user: String,
        #[serde(default)]
        host: String,
        #[serde(default = "ssh_port")]
        port: String,
    },
    Telnet {
        #[serde(default)]
        host: String,
        #[serde(default = "telnet_port")]
        port: String,
    },
    Serial {
        #[serde(default = "first_com_port")]
        port: String,
    },
    /// A distribution of the Windows Subsystem for Linux, started with `wsl.exe`.
    Wsl {
        /// Empty means the default distribution.
        #[serde(default)]
        distribution: String,
        /// Empty means the distribution's default user.
        #[serde(default)]
        user: String,
        /// The folder to start in (`wsl.exe --cd`): `~` is the Linux home folder, a path starting with `/`
        /// a Linux path, anything else a Windows path. Empty means `~`.
        #[serde(default)]
        directory: String,
    },
    Local {
        /// Empty means the default shell.
        #[serde(default)]
        command: String,
        /// Command line arguments for it, such as `-NoLogo`; quotes keep spaces in an argument.
        #[serde(default)]
        args: String,
        /// The folder it starts in. Empty means wherever the app was started; `~` is the home folder.
        #[serde(default)]
        directory: String,
    },
}

impl Endpoint {
    pub fn new(kind: Kind) -> Endpoint {
        match kind {
            Kind::Ssh => Endpoint::Ssh { user: String::new(), host: String::new(), port: ssh_port() },
            Kind::Telnet => Endpoint::Telnet { host: String::new(), port: telnet_port() },
            Kind::Serial => Endpoint::Serial { port: first_com_port() },
            Kind::Local => Endpoint::Local { command: String::new(), args: String::new(), directory: String::new() },
            Kind::Wsl => Endpoint::Wsl { distribution: String::new(), user: String::new(), directory: String::new() },
        }
    }

    pub fn kind(&self) -> Kind {
        match self {
            Endpoint::Ssh { .. } => Kind::Ssh,
            Endpoint::Telnet { .. } => Kind::Telnet,
            Endpoint::Serial { .. } => Kind::Serial,
            Endpoint::Local { .. } => Kind::Local,
            Endpoint::Wsl { .. } => Kind::Wsl,
        }
    }

    /// What to connect to, or what is wrong with the entries. `setup` supplies a serial line's
    /// parameters.
    pub fn target(&self, setup: &Settings) -> Result<Target, String> {
        let port = |text: &str, default: u16| -> Result<u16, String> {
            let p = text.trim();
            if p.is_empty() {
                Ok(default)
            } else {
                p.parse().map_err(|_| "the port must be a number from 1 to 65535".to_string())
            }
        };
        match self {
            Endpoint::Local { command, args, directory } => {
                Ok(Target::Local { command: command.trim().to_string(), args: args.trim().to_string(), directory: directory.trim().to_string() })
            }
            Endpoint::Wsl { distribution, user, directory } => {
                // A name that starts with "-" would be read by wsl.exe as an option.
                let name = |what: &str, text: &str, spaces: bool| -> Result<String, String> {
                    let text = text.trim();
                    if text.starts_with('-') || text.chars().any(|c| c.is_control() || (!spaces && c.is_whitespace())) {
                        return Err(format!("that is not a valid {what}"));
                    }
                    Ok(text.to_string())
                };
                let directory = directory.trim();
                if directory.chars().any(|c| c.is_control()) {
                    return Err("that is not a valid folder".into());
                }
                Ok(Target::Wsl { distribution: name("distribution name", distribution, true)?, user: name("user name", user, false)?, directory: directory.to_string() })
            }
            Endpoint::Telnet { host, .. } | Endpoint::Ssh { host, .. } if host.trim().is_empty() => Err("enter a host name".into()),
            Endpoint::Telnet { host, port: p } => Ok(Target::Telnet { host: host.trim().into(), port: port(p, 23)? }),
            Endpoint::Ssh { user, host, port: p } => {
                Ok(Target::Ssh { user: user.trim().into(), host: host.trim().into(), port: port(p, 22)? })
            }
            Endpoint::Serial { port: p } if p.trim().is_empty() => Err("enter a port name, such as COM1".into()),
            Endpoint::Serial { port: p } => Ok(Target::Serial { port: p.trim().into(), line: serial_line(setup)? }),
        }
    }

    /// One line saying what the profile connects to, for lists that show the type separately: SSH
    /// as `user@host:port` and Telnet as `host:port`, always with the port. An SSH profile with no
    /// user shows the one the login will use, which `default_user` gives for a host.
    pub fn summary(&self, setup: &Settings, default_user: &dyn Fn(&str) -> String) -> String {
        match self.target(setup) {
            Ok(Target::Ssh { user, host, port }) => {
                let user = if user.is_empty() { default_user(&host) } else { user };
                if user.is_empty() { format!("{host}:{port}") } else { format!("{user}@{host}:{port}") }
            }
            Ok(t) => t.label(),
            Err(_) => "(not filled in yet)".into(),
        }
    }
}

/// The PowerShell to start: `pwsh.exe` (PowerShell 7 and later, installed separately) if it is in one of the
/// folders in `path`, otherwise `powershell.exe` (Windows PowerShell 5.1, which comes with Windows).
pub fn find_powershell(path: &std::ffi::OsStr) -> &'static str {
    if std::env::split_paths(path).any(|dir| dir.join("pwsh.exe").is_file()) { "pwsh.exe" } else { "powershell.exe" }
}

/// The serial line's parameters from the Set-Up Communications values. The serial driver has one
/// speed, so the receive speed is not used. "Unchecked" parity is treated as checked.
pub fn serial_line(setup: &Settings) -> Result<SerialLine, String> {
    let text = |id: &str| setup.get_text(id).unwrap_or("");
    let baud = text("transmit_speed")
        .split_whitespace()
        .next()
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| "the transmit speed is not a number".to_string())?;
    let parity = match text("comm_parity") {
        "none" => Parity::None,
        "even" | "even, unchecked" => Parity::Even,
        "odd" | "odd, unchecked" => Parity::Odd,
        other => return Err(format!("a serial port cannot use {other} parity: choose none, even or odd")),
    };
    Ok(SerialLine {
        baud,
        data_bits: if text("comm_word_size").starts_with('7') { 7 } else { 8 },
        parity,
        stop_bits: if text("comm_stop_bits").starts_with('2') { 2 } else { 1 },
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub id: u64,
    pub name: String,
    pub endpoint: Endpoint,
    pub setup: Settings,
    pub prefs: Prefs,
    /// A password is remembered for this (SSH) profile in the system credential store. The password
    /// itself is never in the file; see `secrets.rs`.
    pub password_saved: bool,
}

impl Profile {
    /// Whether to offer to remember a password the user has just typed for this profile: never for
    /// one that is not SSH or whose Preferences say not to ask, otherwise `Some(replacing)`, where
    /// `replacing` is true if a saved password exists (and so was not accepted).
    pub fn offer_to_save(&self) -> Option<bool> {
        (matches!(self.endpoint, Endpoint::Ssh { .. }) && self.prefs.offer_to_save_password).then_some(self.password_saved)
    }
}

/// Every saved profile, and the Set-Up values and Preferences that new ones start from.
#[derive(Debug, Clone)]
pub struct Library {
    pub profiles: Vec<Profile>,
    pub default_setup: Settings,
    pub default_prefs: Prefs,
}

/// How a profile is written to `profiles.json`.
#[derive(Serialize, Deserialize)]
struct ProfileFile {
    #[serde(default)]
    id: u64,
    name: String,
    #[serde(flatten)]
    endpoint: Endpoint,
    #[serde(default)]
    setup: serde_json::Value,
    #[serde(default)]
    prefs: Prefs,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    password_saved: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct LibraryFile {
    #[serde(default)]
    profiles: Vec<serde_json::Value>,
}

impl Library {
    pub fn new(default_setup: Settings, default_prefs: Prefs) -> Library {
        Library { profiles: Vec::new(), default_setup, default_prefs }
    }

    pub fn profile(&self, id: u64) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// The profile a command line asks for: its id, or failing that its name (ignoring case).
    pub fn find(&self, id_or_name: &str) -> Option<&Profile> {
        let wanted = id_or_name.trim();
        wanted.parse::<u64>().ok().and_then(|id| self.profile(id)).or_else(|| self.profiles.iter().find(|p| p.name.eq_ignore_ascii_case(wanted)))
    }

    /// The profiles a first run starts with. On Windows two local shells, started so they give their own
    /// plain prompt, not one set up by Oh My Posh and the like: Command Prompt with `/D` (no AutoRun
    /// commands, which is how Clink is loaded) and PowerShell with `-NoProfile`. `powershell` is the program
    /// for the latter (see [`find_powershell`]). Elsewhere (Linux and macOS), bash, with no arguments and
    /// no start folder.
    pub fn add_starter_profiles(&mut self, windows: bool, powershell: &str) {
        let local = |lib: &mut Library, name: &str, command: &str, args: &str| {
            let id = lib.add(name, Kind::Local);
            if let Some(p) = lib.profile_mut(id) {
                p.endpoint = Endpoint::Local { command: command.into(), args: args.into(), directory: String::new() };
            }
        };
        if windows {
            local(self, "Command Prompt", "cmd.exe", "/D");
            local(self, "PowerShell", powershell, "-NoProfile");
        } else {
            local(self, "Bash", "bash", "");
        }
    }

    pub fn profile_mut(&mut self, id: u64) -> Option<&mut Profile> {
        self.profiles.iter_mut().find(|p| p.id == id)
    }

    /// The Set-Up values of a profile, or the defaults if there is no such profile.
    pub fn setup(&self, id: u64) -> &Settings {
        self.profile(id).map_or(&self.default_setup, |p| &p.setup)
    }

    fn sort(&mut self) {
        self.profiles.sort_by_key(|p| p.name.to_lowercase());
    }

    pub fn name_taken(&self, name: &str, except: Option<u64>) -> bool {
        self.profiles.iter().any(|p| Some(p.id) != except && p.name.eq_ignore_ascii_case(name.trim()))
    }

    /// `base`, or `base 2`, `base 3`... if that name is in use.
    pub fn unique_name(&self, base: &str) -> String {
        let base = base.trim();
        let mut name = base.to_string();
        let mut n = 2;
        while self.name_taken(&name, None) {
            name = format!("{base} {n}");
            n += 1;
        }
        name
    }

    /// Check a name for a new profile or a rename.
    pub fn check_name(&self, name: &str, except: Option<u64>) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() {
            Err("enter a name".into())
        } else if self.name_taken(name, except) {
            Err("there is already a profile with that name".into())
        } else {
            Ok(name.to_string())
        }
    }

    fn next_id(&self) -> u64 {
        self.profiles.iter().map(|p| p.id).max().unwrap_or(0) + 1
    }

    /// Add a profile that starts as a copy of the defaults. The name must already be checked.
    pub fn add(&mut self, name: &str, kind: Kind) -> u64 {
        let id = self.next_id();
        self.profiles.push(Profile {
            id,
            name: name.trim().to_string(),
            endpoint: Endpoint::new(kind),
            setup: self.default_setup.clone(),
            prefs: self.default_prefs.clone(),
            password_saved: false,
        });
        self.sort();
        id
    }

    /// Add a profile called "WSL" that uses the default distribution, for a computer that has WSL with
    /// at least one of `distributions` installed, unless there is a WSL profile already. Gives its id if
    /// one was added.
    pub fn add_default_wsl_profile(&mut self, distributions: &[String]) -> Option<u64> {
        if distributions.is_empty() || self.profiles.iter().any(|p| matches!(p.endpoint, Endpoint::Wsl { .. })) {
            return None;
        }
        let name = self.unique_name("WSL");
        Some(self.add(&name, Kind::Wsl))
    }

    /// Copy a profile under a new name ("Name (copy)").
    pub fn duplicate(&mut self, id: u64) -> Option<u64> {
        let mut copy = self.profile(id)?.clone();
        copy.name = self.unique_name(&format!("{} (copy)", copy.name));
        copy.id = self.next_id();
        let new = copy.id;
        self.profiles.push(copy);
        self.sort();
        Some(new)
    }

    pub fn rename(&mut self, id: u64, name: &str) -> Result<(), String> {
        let name = self.check_name(name, Some(id))?;
        match self.profile_mut(id) {
            Some(p) => p.name = name,
            None => return Err("that profile no longer exists".into()),
        }
        self.sort();
        Ok(())
    }

    pub fn remove(&mut self, id: u64) {
        self.profiles.retain(|p| p.id != id);
    }

    /// The text of `profiles.json`. Each profile's Set-Up is written as what differs from `factory`.
    pub fn profiles_to_json(&self, factory: &Settings) -> String {
        let profiles = self
            .profiles
            .iter()
            .map(|p| {
                let file = ProfileFile {
                    id: p.id,
                    name: p.name.clone(),
                    endpoint: p.endpoint.clone(),
                    setup: p.setup.to_value(Some(factory)),
                    prefs: p.prefs.clone(),
                    password_saved: p.password_saved,
                };
                serde_json::to_value(file).expect("profiles serialise")
            })
            .collect();
        serde_json::to_string_pretty(&LibraryFile { profiles }).expect("profiles serialise")
    }

    /// Replace the profiles with those in `text`. A profile that cannot be read is skipped (and
    /// counted in the result) so one bad entry does not lose the others; so are Set-Up values that
    /// are not valid.
    pub fn load_profiles(&mut self, cat: &Catalogue, factory: &Settings, text: &str) -> Result<usize, String> {
        let file: LibraryFile = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let mut skipped = 0;
        let mut profiles: Vec<Profile> = Vec::new();
        for v in file.profiles {
            let Ok(f) = serde_json::from_value::<ProfileFile>(v) else {
                skipped += 1;
                continue;
            };
            let setup = if f.setup.is_null() {
                factory.clone()
            } else {
                match Settings::from_value(cat, factory, f.setup) {
                    Ok((s, errors)) => {
                        skipped += errors.len();
                        s
                    }
                    Err(_) => {
                        skipped += 1;
                        factory.clone()
                    }
                }
            };
            let name = f.name.trim().to_string();
            if name.is_empty() {
                skipped += 1;
                continue;
            }
            let password_saved = f.password_saved && matches!(f.endpoint, Endpoint::Ssh { .. });
            profiles.push(Profile { id: f.id, name, endpoint: f.endpoint, setup, prefs: f.prefs.clamped(), password_saved });
        }
        // Hand-edited files may lack ids, repeat them or repeat names.
        let mut seen = std::collections::HashSet::new();
        let mut next = profiles.iter().map(|p| p.id).max().unwrap_or(0) + 1;
        for p in &mut profiles {
            if p.id == 0 || !seen.insert(p.id) {
                p.id = next;
                seen.insert(next);
                next += 1;
            }
        }
        let mut taken: Vec<String> = Vec::new();
        for p in &mut profiles {
            let base = p.name.clone();
            let mut candidate = base.clone();
            let mut n = 2;
            while taken.iter().any(|t| t.eq_ignore_ascii_case(&candidate)) {
                candidate = format!("{base} {n}");
                n += 1;
            }
            taken.push(candidate.clone());
            p.name = candidate;
        }
        self.profiles = profiles;
        self.sort();
        Ok(skipped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cat() -> Catalogue {
        Catalogue::load()
    }

    fn library() -> (Catalogue, Settings, Library) {
        let c = cat();
        let factory = Settings::factory(&c);
        let lib = Library::new(factory.clone(), Prefs::default());
        (c, factory, lib)
    }

    fn ssh(host: &str) -> Endpoint {
        Endpoint::Ssh { user: String::new(), host: host.into(), port: "22".into() }
    }

    #[test]
    fn new_endpoints_have_the_standard_ports() {
        let setup = Settings::factory(&cat());
        assert!(Endpoint::new(Kind::Ssh).target(&setup).is_err(), "no host yet");
        assert_eq!(ssh("example.com").target(&setup).unwrap(), Target::Ssh { user: String::new(), host: "example.com".into(), port: 22 });
        assert_eq!(
            Endpoint::Telnet { host: "h".into(), port: "23".into() }.target(&setup).unwrap(),
            Target::Telnet { host: "h".into(), port: 23 }
        );
        assert_eq!(Endpoint::new(Kind::Local).target(&setup).unwrap(), Target::Local { command: String::new(), args: String::new(), directory: String::new() });
        for k in Kind::ALL {
            assert_eq!(Endpoint::new(k).kind(), k);
        }
    }

    #[test]
    fn bad_entries_are_explained() {
        let setup = Settings::factory(&cat());
        let e = Endpoint::Ssh { user: String::new(), host: "h".into(), port: "99999".into() };
        assert!(e.target(&setup).unwrap_err().contains("port"));
        assert!(Endpoint::Serial { port: " ".into() }.target(&setup).unwrap_err().contains("port name"));
        let local = |_: &str| "me".to_string();
        assert_eq!(Endpoint::new(Kind::Telnet).summary(&setup, &local), "(not filled in yet)");
        assert_eq!(ssh("example.com").summary(&setup, &local), "me@example.com:22", "no \"ssh\" in front, and the user the login will use");
        assert_eq!(ssh("example.com").summary(&setup, &|_| String::new()), "example.com:22", "nothing to show when that is unknown");
        let named = Endpoint::Ssh { user: "steve".into(), host: "vms".into(), port: "2222".into() };
        assert_eq!(named.summary(&setup, &local), "steve@vms:2222", "a named user wins");
        assert_eq!(Endpoint::Telnet { host: "old".into(), port: "23".into() }.summary(&setup, &local), "old:23");
    }

    #[test]
    fn the_serial_line_comes_from_the_setup_values() {
        let c = cat();
        let mut setup = Settings::factory(&c);
        let e = Endpoint::Serial { port: "COM3".into() };
        assert_eq!(e.target(&setup).unwrap(), Target::Serial { port: "COM3".into(), line: SerialLine::default() });
        setup.set(&c, "transmit_speed", "19200 baud").unwrap();
        setup.set(&c, "comm_word_size", "7 bits").unwrap();
        setup.set(&c, "comm_parity", "even").unwrap();
        setup.set(&c, "comm_stop_bits", "2 bits").unwrap();
        assert_eq!(e.summary(&setup, &|_| String::new()), "COM3 19200 7E2");
        setup.set(&c, "comm_parity", "odd, unchecked").unwrap();
        assert_eq!(serial_line(&setup).unwrap().parity, Parity::Odd);
        setup.set(&c, "comm_parity", "mark").unwrap();
        assert!(e.target(&setup).unwrap_err().contains("mark parity"));
    }

    #[test]
    fn a_new_profile_copies_the_defaults_and_then_stands_alone() {
        let (c, _, mut lib) = library();
        lib.default_setup.set(&c, "auto_wrap", true).unwrap();
        lib.default_prefs.colors = "green".into();
        let a = lib.add("A", Kind::Ssh);
        assert_eq!(lib.profile(a).unwrap().setup.get_bool("auto_wrap"), Some(true));
        assert_eq!(lib.profile(a).unwrap().prefs.colors, "green");
        // Changing the defaults later does not touch it, and the other way round.
        lib.default_prefs.colors = "amber".into();
        lib.profile_mut(a).unwrap().setup.set(&c, "auto_wrap", false).unwrap();
        assert_eq!(lib.profile(a).unwrap().prefs.colors, "green");
        assert_eq!(lib.default_setup.get_bool("auto_wrap"), Some(true));
        assert_eq!(lib.setup(a).get_bool("auto_wrap"), Some(false));
        assert_eq!(lib.setup(999).get_bool("auto_wrap"), Some(true), "an unknown profile falls back to the defaults");
    }

    #[test]
    fn names_are_checked_sorted_and_made_unique() {
        let (_, _, mut lib) = library();
        let b = lib.add("beta", Kind::Local);
        let a = lib.add("Alpha", Kind::Local);
        let names = |l: &Library| l.profiles.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&lib), ["Alpha", "beta"]);
        assert!(lib.check_name("  ", None).is_err());
        assert!(lib.check_name("ALPHA", None).is_err(), "names differ by more than case");
        assert!(lib.check_name("ALPHA", Some(a)).is_ok(), "a profile may keep its own name");
        lib.rename(b, " Zulu ").unwrap();
        assert_eq!(names(&lib), ["Alpha", "Zulu"]);
        assert!(lib.rename(b, "alpha").is_err());
        let c1 = lib.duplicate(a).unwrap();
        let c2 = lib.duplicate(a).unwrap();
        assert_eq!(lib.profile(c1).unwrap().name, "Alpha (copy)");
        assert_eq!(lib.profile(c2).unwrap().name, "Alpha (copy) 2");
        assert!(c1 != a && c1 != c2);
        lib.remove(a);
        assert!(lib.profile(a).is_none() && lib.duplicate(a).is_none());
    }

    #[test]
    fn profiles_round_trip_through_json() {
        let (c, factory, mut lib) = library();
        let id = lib.add("Vax", Kind::Serial);
        {
            let p = lib.profile_mut(id).unwrap();
            p.endpoint = Endpoint::Serial { port: "COM4".into() };
            p.setup.set(&c, "transmit_speed", "38400 baud").unwrap();
            p.prefs.colors = "amber".into();
        }
        let t = lib.add("Box", Kind::Ssh);
        lib.profile_mut(t).unwrap().endpoint = Endpoint::Ssh { user: "me".into(), host: "box".into(), port: "2200".into() };
        lib.profile_mut(t).unwrap().password_saved = true;
        let text = lib.profiles_to_json(&factory);
        assert_eq!(text.matches("password_saved").count(), 1, "only written where it is set, and never a password");
        assert!(text.contains("38400 baud") && !text.contains("auto_wrap"), "only what differs from the factory settings is written");
        assert!(text.contains("\"type\": \"serial\"") && text.contains("\"host\": \"box\""));
        assert!(text.find("\"name\"").unwrap() < text.find("\"type\"").unwrap(), "a profile starts with its name and type");
        let mut back = Library::new(factory.clone(), Prefs::default());
        assert_eq!(back.load_profiles(&c, &factory, &text).unwrap(), 0);
        assert_eq!(back.profiles, lib.profiles);
    }

    #[test]
    fn a_first_run_starts_with_plain_shells_on_windows_and_bash_elsewhere() {
        let (_, factory, mut lib) = library();
        lib.add_starter_profiles(true, "pwsh.exe");
        let shown: Vec<_> = lib.profiles.iter().map(|p| (p.name.as_str(), p.endpoint.target(&factory).unwrap())).collect();
        assert_eq!(
            shown,
            [
                ("Command Prompt", Target::Local { command: "cmd.exe".into(), args: "/D".into(), directory: String::new() }),
                ("PowerShell", Target::Local { command: "pwsh.exe".into(), args: "-NoProfile".into(), directory: String::new() }),
            ]
        );
        let (_, factory, mut lib) = library();
        lib.add_starter_profiles(false, "pwsh.exe");
        assert_eq!(lib.profiles.len(), 1);
        assert_eq!(lib.profiles[0].name, "Bash");
        assert_eq!(lib.profiles[0].endpoint.target(&factory).unwrap(), Target::Local { command: "bash".into(), args: String::new(), directory: String::new() }, "no arguments, no folder");
    }

    #[test]
    fn pwsh_is_preferred_when_it_is_installed_and_windows_powershell_is_the_fallback() {
        let dir = std::env::temp_dir().join(format!("vt520-pwsh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let other = std::env::join_paths([std::env::temp_dir().join("vt520-no-such-folder")]).unwrap();
        assert_eq!(find_powershell(&other), "powershell.exe");
        std::fs::write(dir.join("pwsh.exe"), b"").unwrap();
        let both = std::env::join_paths([std::env::temp_dir().join("vt520-no-such-folder"), dir.clone()]).unwrap();
        assert_eq!(find_powershell(&both), "pwsh.exe");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_default_wsl_profile_is_added_only_where_there_is_a_distribution_and_no_wsl_profile() {
        let (_, factory, mut lib) = library();
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(lib.add_default_wsl_profile(&[]), None, "WSL with nothing installed in it");
        assert!(lib.profiles.is_empty());
        let id = lib.add_default_wsl_profile(&names(&["Ubuntu", "Debian"])).expect("added");
        let p = lib.profile(id).unwrap();
        assert_eq!(p.name, "WSL");
        assert_eq!(p.endpoint.target(&factory).unwrap(), Target::Wsl { distribution: String::new(), user: String::new(), directory: String::new() }, "all defaults");
        assert_eq!(lib.add_default_wsl_profile(&names(&["Ubuntu"])), None, "not a second one");
        // A name taken by something else is not clashed with.
        let (_, _, mut lib) = library();
        lib.add("WSL", Kind::Ssh);
        let id = lib.add_default_wsl_profile(&names(&["Ubuntu"])).unwrap();
        assert_eq!(lib.profile(id).unwrap().name, "WSL 2");
    }

    #[test]
    fn a_wsl_profile_may_be_left_entirely_to_the_defaults_and_is_checked_when_filled_in() {
        let (c, factory, mut lib) = library();
        let id = lib.add("Linux", Kind::Wsl);
        assert_eq!(Kind::Wsl.label(), "WSL");
        assert_eq!(
            lib.profile(id).unwrap().endpoint.target(&factory).unwrap(),
            Target::Wsl { distribution: String::new(), user: String::new(), directory: String::new() },
            "no distribution, user or folder is fine"
        );
        let wsl = |d: &str, u: &str, f: &str| Endpoint::Wsl { distribution: d.into(), user: u.into(), directory: f.into() };
        assert_eq!(
            wsl(" Ubuntu-22.04 ", " alice ", " ~/src ").target(&factory).unwrap(),
            Target::Wsl { distribution: "Ubuntu-22.04".into(), user: "alice".into(), directory: "~/src".into() },
            "surrounding spaces are dropped"
        );
        assert!(wsl("-x", "", "").target(&factory).is_err(), "not an option for wsl.exe");
        assert!(wsl("", "--root", "").target(&factory).is_err());
        assert!(wsl("", "two words", "").target(&factory).is_err(), "no spaces in a user name");
        assert!(wsl("My Distro", "", "").target(&factory).is_ok(), "a distribution name may have spaces");
        assert!(wsl("", "", "a\nb").target(&factory).is_err());
        // It is saved and loaded like the others.
        lib.profile_mut(id).unwrap().endpoint = wsl("sipdev", "steve", "/home/steve/src");
        let text = lib.profiles_to_json(&factory);
        assert!(text.contains("\"type\": \"wsl\"") && text.contains("\"distribution\": \"sipdev\""), "{text}");
        let mut back = Library::new(factory.clone(), Prefs::default());
        back.load_profiles(&c, &factory, &text).unwrap();
        assert_eq!(back.profiles, lib.profiles);
        assert_eq!(back.profile(id).unwrap().endpoint.summary(&factory, &|_| String::new()), "steve@sipdev");
    }

    #[test]
    fn a_local_profile_keeps_its_arguments_and_older_files_without_them_still_load() {
        let (c, factory, mut lib) = library();
        let id = lib.add("PowerShell", Kind::Local);
        lib.profile_mut(id).unwrap().endpoint = Endpoint::Local { command: "pwsh".into(), args: "-NoLogo -NoProfile".into(), directory: "~/work".into() };
        let text = lib.profiles_to_json(&factory);
        let mut back = Library::new(factory.clone(), Prefs::default());
        back.load_profiles(&c, &factory, &text).unwrap();
        assert_eq!(back.profiles, lib.profiles);
        let target = back.profile(id).unwrap().endpoint.target(&factory).unwrap();
        assert_eq!(target, Target::Local { command: "pwsh".into(), args: "-NoLogo -NoProfile".into(), directory: "~/work".into() });
        // A file written before arguments existed has none, and loads.
        let old = text
            .replace(",\n      \"args\": \"-NoLogo -NoProfile\"", "")
            .replace(",\n      \"directory\": \"~/work\"", "")
            .replace("\"args\": \"-NoLogo -NoProfile\"", "")
            .replace("\"directory\": \"~/work\"", "");
        assert!(!old.contains("args") && !old.contains("directory"), "{old}");
        let mut older = Library::new(factory.clone(), Prefs::default());
        older.load_profiles(&c, &factory, &old).unwrap();
        assert_eq!(older.profile(id).unwrap().endpoint, Endpoint::Local { command: "pwsh".into(), args: String::new(), directory: String::new() });
    }

    #[test]
    fn whether_to_offer_to_save_passwords_is_inherited_from_the_default_preferences() {
        let (_, _, mut lib) = library();
        let first = lib.add("First", Kind::Ssh);
        assert_eq!(lib.profile(first).unwrap().offer_to_save(), Some(false), "on unless turned off");
        lib.default_prefs.offer_to_save_password = false;
        let second = lib.add("Second", Kind::Ssh);
        assert_eq!(lib.profile(second).unwrap().offer_to_save(), None, "a new profile copies the default");
        assert_eq!(lib.profile(first).unwrap().offer_to_save(), Some(false), "existing ones are not touched");
    }

    #[test]
    fn an_offer_to_save_a_password_is_made_only_where_it_makes_sense() {
        let (_, _, mut lib) = library();
        let ssh = lib.add("Box", Kind::Ssh);
        let telnet = lib.add("Old", Kind::Telnet);
        assert_eq!(lib.profile(ssh).unwrap().offer_to_save(), Some(false));
        assert_eq!(lib.profile(telnet).unwrap().offer_to_save(), None, "only SSH profiles have passwords");
        lib.profile_mut(ssh).unwrap().password_saved = true;
        assert_eq!(lib.profile(ssh).unwrap().offer_to_save(), Some(true), "it would replace the saved one");
        lib.profile_mut(ssh).unwrap().prefs.offer_to_save_password = false;
        assert_eq!(lib.profile(ssh).unwrap().offer_to_save(), None, "not when told not to ask");
    }

    #[test]
    fn bad_entries_in_the_file_are_skipped_not_fatal() {
        let (c, factory, mut lib) = library();
        let text = r#"{"profiles": [
            {"name": "Good", "type": "telnet", "host": "h"},
            {"name": "Odd type", "type": "carrier-pigeon"},
            {"type": "local"},
            {"name": "good", "id": 7, "type": "local", "setup": {"values": {"auto_wrap": true, "bogus": 1}}},
            {"name": "Third", "id": 7, "type": "ssh", "host": "x", "port": "2222", "prefs": {"font_height": 500}}
        ]}"#;
        let skipped = lib.load_profiles(&c, &factory, text).unwrap();
        assert_eq!(skipped, 3, "two unreadable profiles and one bad Set-Up value");
        let names: Vec<_> = lib.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Good", "good 2", "Third"], "a repeated name is made distinct");
        let ids: std::collections::HashSet<_> = lib.profiles.iter().map(|p| p.id).collect();
        assert_eq!(ids.len(), 3);
        assert!(ids.iter().all(|&i| i != 0));
        let good = &lib.profiles[0];
        assert_eq!(good.endpoint, Endpoint::Telnet { host: "h".into(), port: "23".into() });
        assert_eq!(good.prefs, Prefs::default());
        assert_eq!(lib.profiles[1].setup.get_bool("auto_wrap"), Some(true));
        assert_eq!(lib.profiles[2].prefs.font_height, crate::prefs::MAX_FONT_HEIGHT, "out-of-range values are clamped");
        assert!(lib.load_profiles(&c, &factory, "{ nope").is_err());
        assert_eq!(lib.profiles.len(), 3, "an unreadable file leaves the profiles alone");
    }

    #[test]
    fn a_profile_is_found_by_id_or_by_name() {
        let mut lib = Library::new(Settings::factory(&Catalogue::load()), Prefs::default());
        lib.add_starter_profiles(false, "");
        let first = lib.profiles[0].clone();
        assert_eq!(lib.find(&first.id.to_string()).map(|p| p.id), Some(first.id));
        assert_eq!(lib.find(&first.name.to_uppercase()).map(|p| p.id), Some(first.id));
        assert!(lib.find("no such profile").is_none());
        assert!(lib.find("").is_none());
    }
}
