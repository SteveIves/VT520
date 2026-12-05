//! The application window: tabs of sessions, the Profiles page, the status line.

mod about;
mod profile_pages;

use crate::dialog;
use crate::font::{wanted_characters, BitmapFont};
use crate::input;
use crate::layout;
use crate::prefs::{Prefs, ResizeMode};
use crate::profiles::{Endpoint, Kind, Library};
use crate::secrets;
use crate::render::{self, Atlas, Colors, PaintOptions};
use crate::scrollbar;
use crate::selection::{self, Selection};
use crate::session::Session;
use crate::single_instance::{self, Request};
use crate::ssh::{Interaction, Question, QuestionKind};
use crate::state::{State, WindowState};
use crate::tabs;
use crate::winkeys;
use crate::transport::{Connection, Target};
use profile_pages::{EditTarget, PageState, PasswordOffer, Picker};
use eframe::egui::{self, Pos2, Rect, Sense, Vec2};
use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use vt520_core::Terminal;
use vt520_keyboard::{LocalFunction, Style};
use vt520_setup::settings::Settings;
use vt520_setup::Catalogue;

/// The VT520's character cell, which the built-in font is drawn at by default.
const DEFAULT_CELL: (usize, usize) = (10, 20);

/// `%APPDATA%` on Windows, `~/.config` elsewhere (as the README and the user guide say).
fn config_base() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Directory for settings, the optional font, printer output and the trace log.
pub fn config_dir() -> PathBuf {
    config_base().join("SteveIves").join("vt520")
}

/// What fills the main area: a terminal, or the Profiles page.
#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Terminal,
    Profiles,
}

/// A question waiting for an answer before live connections are cut.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirm {
    /// Quit the application with this many connected sessions.
    Quit(usize),
    CloseTab(usize),
    /// Delete the profile with this id.
    DeleteProfile(u64),
}

pub struct App {
    cat: Catalogue,
    /// The factory Set-Up values, which saved profiles are stored relative to.
    factory: Settings,
    /// The saved profiles, and the defaults new ones start from (`default-settings.json`, `default-preferences.json`).
    lib: Library,
    settings_path: PathBuf,
    prefs_path: PathBuf,
    profiles_path: PathBuf,
    /// Whether WSL is installed and which distributions it has (found out in the background).
    wsl: crate::wsl::Wsl,
    /// What draws the window: the graphics adapter, its backend and kind (a CPU one, on a machine with no GPU,
    /// makes every frame slow). Shown in About and written to the trace.
    renderer: String,
    /// When the last frame began, for the trace.
    last_frame: Option<std::time::Instant>,
    /// What is remembered between runs: the window's place and the profile used last.
    state: State,
    state_path: PathBuf,
    /// A user-supplied BDF font; `None` means the built-in font, redrawn at whatever size fits.
    user_font: Option<BitmapFont>,
    wanted: Vec<char>,
    /// TrueType data chosen in Preferences, drawn instead of the built-in font.
    ttf: Option<Vec<u8>>,
    /// The font file the atlas was built from: the active tab's, which can differ from the next one's.
    loaded_font_file: String,
    /// Characters already looked for in the font, so one the font lacks is not retried every frame.
    tried_glyphs: HashSet<char>,
    atlas_dirty: bool,
    selection: Option<(usize, Selection)>,
    /// Mouse-wheel movement not yet enough for a whole line of scroll-back, in points.
    wheel: f32,
    confirm: Option<Confirm>,
    /// The user agreed to quit, so the next close request goes through.
    quit_confirmed: bool,
    atlas: Atlas,
    sessions: Vec<Session>,
    active: usize,
    view: View,
    /// There was a tab last frame, so closing the last one can be noticed.
    had_sessions: bool,
    pages: PageState,
    /// The pop-up the + button opens, to pick a profile to open a connection from.
    picker: Option<Picker>,
    /// Offers to remember a password the user typed, waiting for an answer.
    offers: Vec<PasswordOffer>,
    /// A connection being opened on a background thread, started from the picker.
    pending: Option<Pending>,
    notice: Option<String>,
    /// Start-up work still to do on the first frame: `Some` until then, holding the profile asked for on the
    /// command line, if any.
    startup: Option<Option<String>>,
    /// Launches handed over by later copies of the app (see `single_instance`), when listening for them.
    requests: Option<Receiver<Request>>,
    /// Requests waiting for a pop-up to close.
    queued: VecDeque<Request>,
    /// The About view is showing over the main area. Not remembered between runs.
    about: bool,
    /// The program options pop-up is open. Not remembered between runs.
    options: bool,
    // Window fitting.
    /// Screen size in points minus the central area: what the window adds around the terminal.
    chrome: Vec2,
    /// The grid the window last imposed on the active session, and the grid last seen on it.
    last_win: (usize, usize),
    last_grid: (usize, usize),
    last_cell: (usize, usize),
    last_sessions: usize,
    /// When the zoom last changed, so its percentage can be shown for a moment (as a web browser does).
    zoom_shown: Option<std::time::Instant>,
    /// The title last given to the window, so it is only sent again when it changes.
    window_title: String,
    last_active: usize,
}

impl Drop for App {
    fn drop(&mut self) {
        if self.requests.is_some() {
            single_instance::stop(&config_dir());
        }
    }
}

impl App {
    /// `launch_profile` is a profile asked for on the command line (`--profile`), to connect at start-up.
    ///
    /// `renderer` says what draws the window, for the About view and the trace.
    pub fn new(ctx: &egui::Context, renderer: String, launch_profile: Option<String>) -> App {
        winkeys::set_context(ctx.clone());
        crate::wake::set(ctx.clone());
        let cat = Catalogue::load();
        let factory = Settings::factory(&cat);
        let dir = config_dir();
        let settings_path = dir.join("default-settings.json");
        let prefs_path = dir.join("default-preferences.json");
        let profiles_path = dir.join("profiles.json");
        let mut notice = None;
        // The defaults for new profiles: the Set-Up values and Preferences files. They used to be
        // called settings.json and prefs.json; keep what is in them.
        migrate_file(&dir.join("settings.json"), &settings_path);
        migrate_file(&dir.join("prefs.json"), &prefs_path);
        let mut default_setup = factory.clone();
        if settings_path.exists() {
            match Settings::load_file(&cat, &factory, &settings_path) {
                Ok((s, errors)) => {
                    if !errors.is_empty() {
                        notice = Some(format!("{} saved setting(s) were ignored", errors.len()));
                    }
                    default_setup = s;
                }
                Err(e) => notice = Some(format!("could not read settings: {e}")),
            }
        }
        let default_prefs = Prefs::load(&prefs_path).unwrap_or_else(|e| {
            notice = Some(format!("could not read preferences: {e}"));
            Prefs::default()
        });
        // First run: write every default out so the files can be edited by hand.
        if !settings_path.exists() {
            let _ = default_setup.save_file(&settings_path);
        }
        if !prefs_path.exists() {
            let _ = default_prefs.save(&prefs_path);
        }
        let mut lib = Library::new(default_setup, default_prefs);
        match std::fs::read_to_string(&profiles_path) {
            Ok(text) => match lib.load_profiles(&cat, &factory, &text) {
                Ok(0) => {}
                Ok(n) => notice = Some(format!("{n} saved profile setting(s) could not be read and were ignored")),
                Err(e) => notice = Some(format!("could not read profiles: {e}")),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // First run: plain local shells (see `Library::add_starter_profiles`).
                let path = std::env::var_os("PATH").unwrap_or_default();
                lib.add_starter_profiles(cfg!(windows), crate::profiles::find_powershell(&path));
                let _ = write_file(&profiles_path, &lib.profiles_to_json(&factory));
            }
            Err(e) => notice = Some(format!("could not read profiles: {e}")),
        }
        let state_path = dir.join("state.json");
        let state = State::load(&state_path);
        let start_view = if state.show_profile_list { View::Profiles } else { View::Terminal };
        let requests = state.single_instance.then(|| {
            let ctx = ctx.clone();
            single_instance::listen(&dir, move || ctx.request_repaint())
        }).flatten();
        let last_profile = state.last_profile.filter(|&id| lib.profile(id).is_some());
        let user_font = load_user_font(&dir, &mut notice);
        let wanted = wanted_characters();
        let ttf = load_ttf(&lib.default_prefs.font_file).0;
        let atlas = match (&user_font, &ttf) {
            (Some(f), None) => Atlas::new(ctx, f),
            _ => Atlas::new(ctx, &builtin_font(ttf.as_deref(), DEFAULT_CELL, &wanted)),
        };
        let loaded_font_file = lib.default_prefs.font_file.clone();
        // Without a choice of their own the app follows the system's light or dark setting.
        if let Some(light) = state.light_mode {
            ctx.set_theme(theme_of(light));
        }
        if let Some(zoom) = state.saved_zoom() {
            ctx.set_zoom_factor(zoom);
        }
        App {
            cat,
            factory,
            lib,
            settings_path,
            prefs_path,
            profiles_path,
            wsl: crate::wsl::Wsl::new(),
            renderer,
            last_frame: None,
            state,
            state_path,
            user_font,
            wanted,
            ttf,
            loaded_font_file,
            tried_glyphs: HashSet::new(),
            atlas_dirty: false,
            selection: None,
            wheel: 0.0,
            confirm: None,
            quit_confirmed: false,
            atlas,
            sessions: Vec::new(),
            active: 0,
            // Nothing is open at start-up, so begin on the list of profiles to open, unless that is turned off in the
            // program options.
            view: start_view,
            had_sessions: false,
            // The profile used last is the one picked to begin with.
            pages: PageState::new(last_profile),
            picker: None,
            offers: Vec::new(),
            pending: None,
            notice,
            startup: Some(launch_profile),
            requests,
            queued: VecDeque::new(),
            about: false,
            options: false,
            chrome: Vec2::new(16.0, 90.0),
            last_win: (0, 0),
            last_grid: (0, 0),
            last_cell: (0, 0),
            last_sessions: 0,
            zoom_shown: None,
            window_title: "VT520".to_string(),
            last_active: 0,
        }
    }

    /// Whose remembered password to look up for a connection from `profile`: only when the profile
    /// says it has one.
    fn remembered(&self, profile: u64) -> Option<(u64, Endpoint)> {
        let p = self.lib.profile(profile)?;
        p.password_saved.then(|| (p.id, p.endpoint.clone()))
    }

    /// Preferences of the tab being shown, or the defaults when there is none.
    fn active_prefs(&self) -> &Prefs {
        self.sessions.get(self.active).map_or(&self.lib.default_prefs, |s| &s.prefs)
    }

    /// A new terminal for `profile`. When its Preferences let the window decide the size, the terminal starts at the
    /// size the window has room for now, so the host is told the real size when it connects and not the Set-Up's
    /// 80x24 (the window would only be fitted a frame later, after a login may already have asked).
    fn new_terminal(&self, profile: u64) -> Terminal {
        let mut t = Terminal::with_config(self.lib.setup(profile).terminal_config());
        let change = self.lib.profile(profile).map_or(self.lib.default_prefs.resize, |p| p.prefs.resize) == ResizeMode::ChangeSize;
        if change && self.last_win.0 > 0 && self.last_win.1 > 0 {
            t.resize_window(self.last_win.0, self.last_win.1);
        }
        t
    }

    /// Start opening a connection without blocking the window. `poll_pending` finishes the job.
    /// With `reuse`, the connection replaces the ended one in that tab instead of opening a new tab.
    /// `profile` is the profile it belongs to; its Set-Up shapes the new terminal.
    fn start_connect(&mut self, ctx: &egui::Context, profile: u64, target: Target, reuse: Option<usize>) {
        let (term, cols, rows) = match reuse.and_then(|i| self.sessions.get(i)) {
            Some(s) => (None, s.term.cols() as u16, s.term.rows() as u16),
            None => {
                let t = self.new_terminal(profile);
                let (c, r) = (t.cols() as u16, t.rows() as u16);
                (Some(t), c, r)
            }
        };
        let (rx, questions, typed) = spawn_open(ctx, target.clone(), cols, rows, self.remembered(profile), self.term_type(profile));
        self.pending = Some(Pending { profile, target, term, reuse, rx, typed, save_password: false, cancelled: false, questions, question: None, answer: String::new() });
    }

    fn poll_pending(&mut self) {
        let Some(p) = self.pending.as_mut() else { return };
        if p.question.is_none() {
            if let Ok(q) = p.questions.try_recv() {
                p.question = Some(q);
            }
        }
        let outcome = match p.rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the connection attempt failed".to_string()),
        };
        let Some(p) = self.pending.take() else { return };
        match (outcome, p.term, p.reuse) {
            (Ok(conn), Some(term), _) => {
                self.add_session(Session::with_connection(p.target, conn, term, Style::IbmPc), p.profile);
                self.remember_typed_password(p.profile, &p.typed, p.save_password);
                self.picker = None;
            }
            (Ok(conn), None, Some(i)) => {
                // The tab may have been closed or replaced while we waited; then the connection is dropped.
                if let Some(s) = self.sessions.get_mut(i).filter(|s| s.conn.is_none() && s.target == p.target) {
                    s.attach(conn);
                    self.remember_typed_password(p.profile, &p.typed, p.save_password);
                }
            }
            (Ok(_), None, None) => {}
            (Err(e), _, Some(i)) => {
                if let Some(s) = self.sessions.get_mut(i) {
                    s.reconnect_failed(&e);
                }
            }
            (Err(_), _, None) if p.cancelled => self.picker = None,
            (Err(e), _, None) => {
                if let Some(d) = self.picker.as_mut() {
                    d.error = Some(e);
                }
            }
        }
    }

    /// Whether this connection asks its questions in the terminal rather than in a dialog.
    fn asks_in_terminal(prefs: &Prefs, target: &Target) -> bool {
        prefs.ssh_prompts_in_terminal && matches!(target, Target::Ssh { .. })
    }

    /// Open a tab straight away; it shows the progress and asks its questions itself.
    fn open_in_tab(&mut self, ctx: &egui::Context, profile: u64, target: Target) {
        let term = self.new_terminal(profile);
        let (outcome, questions, typed) = spawn_open(ctx, target.clone(), term.cols() as u16, term.rows() as u16, self.remembered(profile), self.term_type(profile));
        let mut s = Session::connecting(target, term, Style::IbmPc, outcome, questions);
        s.typed = Some(typed);
        self.add_session(s, profile);
    }

    /// Carry out what the user did in the connecting panel.
    fn apply_panel(&mut self, action: PanelAction) {
        match action {
            // Cancelling is the end of it: the pop-up that started the connection goes too.
            PanelAction::Cancel => {
                self.pending = None;
                self.picker = None;
            }
            PanelAction::Answer(answer) => {
                if let Some(p) = self.pending.as_mut() {
                    if let Some(q) = p.question.take() {
                        // Cancelling a password or passphrase prompt (as opposed to saying no to a
                        // host key) ends the attempt without an error to show.
                        if answer.is_none() && q.kind != QuestionKind::Confirm {
                            p.cancelled = true;
                        }
                        let _ = q.reply.send(answer);
                    }
                    p.answer.clear();
                }
            }
        }
    }

    /// A small window for connections not started from the picker (reconnecting a tab).
    fn connecting_window(&mut self, ctx: &egui::Context) {
        if self.picker.is_some() {
            return;
        }
        let offer = self.pending.as_ref().and_then(|p| self.lib.profile(p.profile)).and_then(|p| p.offer_to_save());
        let Some(p) = self.pending.as_mut() else { return };
        let mut action = None;
        dialog::modal(ctx, "connecting", "Connecting", |ui| {
            action = pending_panel(ui, p, offer);
        });
        if let Some(a) = action {
            self.apply_panel(a);
        }
    }

    /// Show a new tab for a connection opened from `profile`. The tab takes a copy of the
    /// profile's Preferences.
    /// The terminal type to announce for a connection made from this profile.
    fn term_type(&self, profile: u64) -> String {
        let prefs = self.lib.profile(profile).map_or(&self.lib.default_prefs, |p| &p.prefs);
        prefs.term_type().to_string()
    }

    fn add_session(&mut self, mut s: Session, profile: u64) {
        s.profile = profile;
        s.prefs = self.lib.profile(profile).map_or_else(|| self.lib.default_prefs.clone(), |p| p.prefs.clone());
        s.name = self.lib.profile(profile).map(|p| p.name.clone()).unwrap_or_default();
        s.term.set_utf8(s.prefs.utf8);
        s.term.set_reports_colour(s.prefs.ansi_colors);
        s.term.set_scrollback_limit(s.prefs.scrollback_lines);
        let dir = config_dir();
        let _ = std::fs::create_dir_all(&dir);
        s.print_file = Some(dir.join("print.txt"));
        if s.prefs.trace {
            s.start_trace(&dir.join("trace.log"));
            s.note(&format!("version {}, renderer {}", crate::VERSION, if self.renderer.is_empty() { "unknown" } else { &self.renderer }));
        }
        self.sessions.push(s);
        self.active = self.sessions.len() - 1;
        self.view = View::Terminal;
    }

    fn close(&mut self, i: usize) {
        if i < self.sessions.len() {
            self.sessions.remove(i);
            self.active = self.active.min(self.sessions.len().saturating_sub(1));
        }
    }

    /// Open the pop-up that edits a profile.
    fn open_edit(&mut self, id: u64) {
        self.pages.open_edit(EditTarget::Profile(id));
        self.view = View::Profiles;
    }

    fn local_function(&mut self, f: LocalFunction) {
        match f {
            LocalFunction::SetUp => {
                // The Set-Up key opens the Set-Up of the profile of the active tab, over whatever is showing.
                let id = self.sessions.get(self.active).map_or(0, |s| s.profile);
                let target = if self.lib.profile(id).is_some() { EditTarget::Profile(id) } else { EditTarget::Defaults };
                self.pages.open_settings(target);
            }
            LocalFunction::SessionForward if !self.sessions.is_empty() => self.active = (self.active + 1) % self.sessions.len(),
            LocalFunction::SessionBackward if !self.sessions.is_empty() => {
                self.active = (self.active + self.sessions.len() - 1) % self.sessions.len()
            }
            _ => {}
        }
    }

    /// Switch the whole UI, terminal screens included, between light and dark, and remember the choice.
    fn set_light_mode(&mut self, ctx: &egui::Context, light: bool) {
        ctx.set_theme(theme_of(light));
        self.state.light_mode = Some(light);
        self.save_state();
    }

    /// A pop-up dialog is open: it is modal, so the terminal must not see the keyboard.
    fn modal_open(&self) -> bool {
        self.confirm.is_some() || self.picker.is_some() || self.pending.is_some() || self.pages.dialog.is_some() || self.pages.edit.is_some() || self.pages.settings.is_some() || !self.offers.is_empty() || self.about || self.options
    }

    fn handle_input(&mut self, ctx: &egui::Context) {
        // PF1-PF4, Alt+F3..F10 and the Num Lock lock-in are for a connected terminal with the
        // keyboard only: anywhere else those keys keep their Windows meanings.
        // Tab and the arrow keys are for the host (shell completion, say). On the terminal view egui must not
        // keep focus on a tab button, where the next Enter would "click" it and leave for the Profiles list.
        if self.view == View::Terminal && !self.modal_open() {
            if let Some(id) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
        }
        let terminal_has_keys = ctx.input(|i| i.focused)
            && self.view == View::Terminal
            && !self.modal_open()
            && !ctx.egui_wants_keyboard_input()
            && self.sessions.get(self.active).is_some_and(|s| s.connected());
        winkeys::set_active(terminal_has_keys);
        // Keys the message loop queued. Always drained, so none wait around to be sent later.
        let hooked = winkeys::take();
        // While a pop-up is open, keys belong to it, not to the host.
        if self.view != View::Terminal || self.modal_open() || ctx.egui_wants_keyboard_input() {
            return;
        }
        let events = ctx.input(|i| i.events.clone());
        // Tab switching belongs to the app, not the terminal.
        let mut rest = Vec::new();
        for ev in events {
            match &ev {
                egui::Event::Key { key: egui::Key::PageUp, pressed: true, modifiers, .. } if modifiers.ctrl => {
                    self.local_function(LocalFunction::SessionBackward)
                }
                egui::Event::Key { key: egui::Key::PageDown, pressed: true, modifiers, .. } if modifiers.ctrl => {
                    self.local_function(LocalFunction::SessionForward)
                }
                // Shift+Page Up and Shift+Page Down page through the scroll-back; they are not for the host.
                egui::Event::Key { key: egui::Key::PageUp, pressed: true, modifiers, .. } if modifiers.shift && !modifiers.ctrl => {
                    self.scroll_page(1)
                }
                egui::Event::Key { key: egui::Key::PageDown, pressed: true, modifiers, .. } if modifiers.shift && !modifiers.ctrl => {
                    self.scroll_page(-1)
                }
                egui::Event::Paste(text) => {
                    if let Some(s) = self.sessions.get_mut(self.active) {
                        s.scroll_to_bottom();
                        s.paste(text);
                    }
                }
                _ => rest.push(ev),
            }
        }
        let mut locals = Vec::new();
        if let Some(s) = self.sessions.get_mut(self.active) {
            for ev in hooked.into_iter().chain(input::frame_events(&rest)) {
                self.selection = None;
                // A key typed while scrolled back goes to the host and returns the view to the screen.
                s.scroll_to_bottom();
                locals.extend(s.key(&ev));
            }
        }
        for f in locals {
            self.local_function(f);
        }
    }

    /// Scroll the active tab's view by a page (positive is back), leaving a line of overlap.
    fn scroll_page(&mut self, pages: isize) {
        if let Some(s) = self.sessions.get_mut(self.active) {
            let page = s.term.rows().saturating_sub(1).max(1) as isize;
            s.scroll_by(pages * page);
        }
    }

    /// The program options pop-up: settings for VT520 itself, not for a profile or a connection. They are kept in
    /// `state.json`, and each change is saved at once, so its one button just closes it.
    fn options_window(&mut self, ctx: &egui::Context) {
        if !self.options {
            return;
        }
        // Escape closes it, and so does Enter, unless a text field is being typed in.
        let mut close = dialog::escape_pressed(ctx);
        if !ctx.egui_wants_keyboard_input() && dialog::enter_pressed(ctx) {
            close = true;
        }
        let (mut single, mut show_list) = (self.state.single_instance, self.state.show_profile_list);
        dialog::modal_of_width(ctx, "program-options", "VT520 Program Options", 420.0, |ui| {
            ui.spacing_mut().item_spacing.y = 7.0;
            ui.checkbox(&mut show_list, "Show profile list on startup").on_hover_text(
                "When on, VT520 starts with the list of profiles showing. When off, it starts on an empty terminal view, and the list is a click on the Profiles tab away. Takes effect the next time VT520 starts.",
            );
            ui.checkbox(&mut single, "Launch all connections in a single window").on_hover_text(
                "When on, starting VT520 again (such as from the taskbar's Jump List) connects in a new tab of the window already open, instead of opening another window. Takes effect the next time VT520 starts.",
            );
            ui.add_space(4.0);
            dialog::buttons(ui, |ui| {
                if dialog::default_button(ui, "Close").clicked() {
                    close = true;
                }
            });
        });
        if (single, show_list) != (self.state.single_instance, self.state.show_profile_list) {
            self.state.single_instance = single;
            self.state.show_profile_list = show_list;
            self.save_state();
        }
        if close {
            self.options = false;
        }
    }

    /// Remember the zoom (changed by Ctrl and + or -, or the buttons in the tab strip) for next time.
    fn track_zoom(&mut self, ctx: &egui::Context) {
        let zoom = ctx.zoom_factor();
        if (zoom - self.state.zoom.unwrap_or(1.0)).abs() > 0.001 {
            self.state.zoom = Some(zoom);
            self.save_state();
            self.zoom_shown = Some(std::time::Instant::now());
        }
    }

    /// The window's title: the name of the current connection (what its tab shows) while a terminal is on show, and
    /// just "VT520" otherwise (the Profiles list, or no connection).
    fn track_title(&mut self, ctx: &egui::Context) {
        let title = match self.sessions.get(self.active) {
            Some(s) if self.view == View::Terminal => s.title(),
            _ => "VT520".to_string(),
        };
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }

    /// The zoom as a percentage in the top right corner, for a moment after it changes, so it is plain when it is
    /// back to 100% (Ctrl and 0 do that).
    fn zoom_note(&mut self, ctx: &egui::Context) {
        const SHOWN: std::time::Duration = std::time::Duration::from_millis(1500);
        let Some(at) = self.zoom_shown else { return };
        if at.elapsed() >= SHOWN {
            self.zoom_shown = None;
            return;
        }
        let percent = (ctx.zoom_factor() * 100.0).round();
        egui::Area::new(egui::Id::unique("zoom-note"))
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::RIGHT_TOP, Vec2::new(-12.0, 44.0))
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    // Never wrapped: the box is placed against the right edge, where it is given little room.
                    ui.add(egui::Label::new(egui::RichText::new(format!("{percent}%")).strong()).extend());
                });
            });
        ctx.request_repaint_after(SHOWN - at.elapsed());
    }

    /// Keep track of where the window is, for next time. A maximised window keeps the place it had
    /// before, which un-maximising returns to; a minimised one has no place worth keeping.
    fn track_window(&mut self, ctx: &egui::Context) {
        let (inner, outer, maximized, minimized, scale) = ctx.input(|i| {
            let v = i.viewport();
            (v.inner_rect, v.outer_rect, v.maximized, v.minimized, v.native_pixels_per_point)
        });
        if minimized == Some(true) {
            return;
        }
        let kept = self.state.window.unwrap_or_default();
        self.state.window = if maximized == Some(true) {
            Some(WindowState { maximized: true, ..kept })
        } else if let (Some(inner), Some(outer)) = (inner, outer) {
            Some(WindowState { x: outer.min.x, y: outer.min.y, width: inner.width(), height: inner.height(), scale: scale.unwrap_or(1.0), maximized: false })
        } else {
            self.state.window
        };
    }

    /// Give the taskbar's Jump List the recent profiles that still exist.
    fn refresh_jump_list(&self) {
        let recent: Vec<(u64, String)> = self.state.recent_profiles.iter().filter_map(|&id| self.lib.profile(id)).map(|p| (p.id, p.name.clone())).collect();
        crate::jumplist::update(recent);
    }

    /// The first frame: connect the profile asked for on the command line, and bring the Jump List up
    /// to date (a profile may have been deleted since it was last made).
    fn start_up(&mut self, ctx: &egui::Context) {
        let Some(wanted) = self.startup.take() else { return };
        self.refresh_jump_list();
        let Some(wanted) = wanted else { return };
        match self.lib.find(&wanted).map(|p| p.id) {
            Some(id) => {
                self.pages.selected = Some(id);
                self.picker = Some(Picker { selected: Some(id), error: None });
                self.connect_profile(ctx, id);
            }
            None => self.notice = Some(format!("profile not found: {wanted}")),
        }
    }

    /// Launches from other copies of the app: bring this window forward, and connect the profile they
    /// named in a new tab. Held back while a pop-up is open, so it is not answered under the user's hands.
    fn handle_requests(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.requests {
            self.queued.extend(rx.try_iter());
        }
        if self.queued.is_empty() || self.modal_open() || self.startup.is_some() {
            return;
        }
        while let Some(req) = self.queued.pop_front() {
            if let Some(wanted) = req.profile {
                match self.lib.find(&wanted).map(|p| p.id) {
                    Some(id) => self.connect_profile(ctx, id),
                    None => self.notice = Some(format!("profile not found: {wanted}")),
                }
            }
            // Connecting may have opened a pop-up: the rest wait for it.
            if self.modal_open() {
                break;
            }
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    fn save_state(&self) {
        let _ = self.state.save(&self.state_path);
    }

    /// Open a connection from the profile `id` (the picker shows the progress and any error).
    fn connect_profile(&mut self, ctx: &egui::Context, id: u64) {
        if self.lib.profile(id).is_none() {
            return;
        }
        // The profile used last is the one to pick next time.
        if self.state.last_profile != Some(id) {
            self.state.last_profile = Some(id);
        }
        self.state.push_recent(id);
        self.save_state();
        self.refresh_jump_list();
        self.pages.selected = Some(id);
        let Some(p) = self.lib.profile(id) else { return };
        match p.endpoint.target(&p.setup) {
            Ok(t) => {
                let in_tab = Self::asks_in_terminal(&p.prefs, &t);
                if let Some(d) = self.picker.as_mut() {
                    d.error = None;
                }
                if in_tab {
                    self.open_in_tab(ctx, id, t);
                    self.picker = None;
                } else {
                    self.start_connect(ctx, id, t, None);
                }
            }
            Err(e) => {
                if let Some(d) = self.picker.as_mut() {
                    d.error = Some(e);
                }
            }
        }
    }

    /// Ask before the window closes if connections would be cut.
    fn check_quit(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.quit_confirmed {
            return;
        }
        let live = self.sessions.iter().filter(|s| s.needs_close_confirmation()).count();
        if live > 0 {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm = Some(Confirm::Quit(live));
        }
    }

    fn confirm_window(&mut self, ctx: &egui::Context) {
        let Some(question) = self.confirm else { return };
        let (text, title) = match question {
            Confirm::Quit(1) => ("1 connection is open and will be closed.".to_string(), "Close connection?"),
            Confirm::Quit(n) => (format!("{n} connections are open and will be closed."), "Close connections?"),
            Confirm::DeleteProfile(id) => match self.lib.profile(id) {
                Some(p) => (format!("Delete the profile \"{}\"? Tabs that are open from it stay open.", p.name), "Delete profile?"),
                None => {
                    self.confirm = None;
                    return;
                }
            },
            Confirm::CloseTab(i) => match self.sessions.get(i) {
                Some(s) => (format!("\"{}\" is connected. Closing the tab ends the connection.", s.title()), "Close connection?"),
                None => {
                    self.confirm = None;
                    return;
                }
            },
        };
        let mut answer = None;
        // Enter is Yes, the default; Escape is No.
        if dialog::enter_pressed(ctx) {
            answer = Some(true);
        } else if dialog::escape_pressed(ctx) {
            answer = Some(false);
        }
        dialog::modal(ctx, "confirm", title, |ui| {
            ui.label(text);
            dialog::buttons(ui, |ui| {
                if dialog::default_button(ui, "Yes").clicked() {
                    answer = Some(true);
                }
                if ui.button("No").clicked() {
                    answer = Some(false);
                }
            });
        });
        if let Some(go) = answer {
            self.confirm = None;
            if go {
                match question {
                    Confirm::Quit(_) => {
                        self.quit_confirmed = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    Confirm::CloseTab(i) => self.close(i),
                    Confirm::DeleteProfile(id) => self.delete_profile(id),
                }
            }
        }
    }

    /// Decide the cell size for the active session, keep the atlas in step with it and, in
    /// "change size" mode, keep window and terminal sizes in agreement. Returns how many physical
    /// pixels each pixel of the atlas's glyphs is drawn as.
    fn fit(&mut self, ctx: &egui::Context, avail: Vec2) -> usize {
        let ppp = ctx.pixels_per_point();
        let avail_px = avail * ppp;
        // Each tab has its own Preferences, so the font follows the tab being shown.
        let prefs = self.sessions[self.active].prefs.clone();
        if prefs.font_file != self.loaded_font_file {
            self.loaded_font_file = prefs.font_file.clone();
            let (ttf, err) = load_ttf(&prefs.font_file);
            if let Some(e) = err {
                self.notice = Some(format!("font: {e}"));
            }
            self.ttf = ttf;
            self.atlas_dirty = true;
        }
        let (cols, rows) = {
            let t = &self.sessions[self.active].term;
            (t.cols(), t.rows())
        };
        let change = prefs.resize == ResizeMode::ChangeSize;
        let bdf = if self.ttf.is_some() { None } else { self.user_font.as_ref() };
        let (cell, mag) = match bdf {
            None => {
                let c = if change {
                    layout::builtin_cell(layout::physical(prefs.font_height, ppp))
                } else {
                    layout::fit_builtin_cell(avail_px.x, avail_px.y, cols, rows)
                };
                (c, 1)
            }
            Some(f) => {
                let c = (f.cell_w, f.cell_h);
                (c, if change { layout::physical(prefs.bdf_scale, ppp) } else { layout::fit_int_scale(avail_px.x, avail_px.y, c, cols, rows) })
            }
        };
        if bdf.is_none() && ((self.atlas.cell_w, self.atlas.cell_h) != cell || self.atlas_dirty) {
            self.atlas_dirty = false;
            self.atlas = Atlas::new(ctx, &builtin_font(self.ttf.as_deref(), cell, &self.wanted));
        } else if bdf.is_some() && self.atlas_dirty {
            self.atlas_dirty = false;
            if let Some(f) = bdf {
                self.atlas = Atlas::new(ctx, f);
            }
        }
        let drawn = (cell.0 * mag, cell.1 * mag);

        // A new tab starts at the terminal's own size, so it is fitted to the window like a changed one;
        // otherwise the window would follow it down to 80x24.
        if self.active != self.last_active || drawn != self.last_cell || self.sessions.len() != self.last_sessions {
            self.last_active = self.active;
            self.last_sessions = self.sessions.len();
            self.last_cell = drawn;
            self.last_win = (0, 0);
        }
        if change {
            let win = layout::grid_for_window(avail_px.x, avail_px.y, drawn);
            let s = &mut self.sessions[self.active];
            if win != self.last_win && win.0 > 0 && win.1 > 0 {
                // The window changed: the terminal follows it.
                self.last_win = win;
                if (s.term.cols(), s.term.rows()) != win {
                    s.resize(win.0, win.1);
                }
                self.last_grid = (s.term.cols(), s.term.rows());
            } else if (cols, rows) != self.last_grid {
                // The host changed the size (DECCOLM and so on): the window follows the terminal.
                self.last_grid = (cols, rows);
                let want = Vec2::new((cols * drawn.0) as f32, (rows * drawn.1) as f32) / ppp + self.chrome;
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(want));
            }
        }
        mag
    }

    /// The mouse's ways of moving through the scroll-back: the wheel over the screen or the bar,
    /// a click or drag on the bar, and dragging a selection past the top or bottom of the screen.
    /// `line` is the height of a screen line in points.
    fn scroll_with_mouse(&mut self, ctx: &egui::Context, screen: &egui::Response, bar_response: &egui::Response, area: Rect, bar: Rect, line: f32) {
        let Some(s) = self.sessions.get_mut(self.active) else { return };
        // The wheel. A notch is a few lines; a touch pad's smaller movements add up to whole lines.
        if screen.hovered() || bar_response.hovered() {
            let (dy, zoom) = ctx.input(|i| (i.smooth_scroll_delta.y, i.modifiers.ctrl));
            if dy != 0.0 && !zoom {
                self.wheel = (self.wheel + dy).clamp(-3.0 * line, 3.0 * line + dy.abs());
            }
        }
        let lines = (self.wheel / line).trunc();
        if lines != 0.0 {
            self.wheel -= lines * line;
            s.scroll_by(lines as isize);
        }
        // The bar: the thumb goes to the pointer, for a click on the track as for a drag.
        let history = s.term.history_len();
        if bar_response.is_pointer_button_down_on() && history > 0 {
            if let Some(p) = ctx.pointer_interact_pos() {
                s.scroll_to(scrollbar::offset_for(p.y - bar.min.y, bar.height(), s.term.rows(), history));
            }
        }
        // Dragging a selection above or below the screen scrolls it, faster the further out.
        if screen.dragged_by(egui::PointerButton::Primary) {
            if let Some(p) = ctx.pointer_interact_pos() {
                let beyond = if p.y < area.min.y { area.min.y - p.y } else if p.y > area.max.y { area.max.y - p.y } else { 0.0 };
                if beyond != 0.0 {
                    let speed = 1.0 + (beyond.abs() / line / 2.0).min(8.0);
                    s.scroll_by((speed * beyond.signum()) as isize);
                    ctx.request_repaint();
                }
            }
        }
    }

    fn central(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let full = ui.available_size();
        // The window adds the scroll bar's strip to everything else around the screen.
        self.chrome = ctx.content_rect().size() - full + Vec2::new(scrollbar::WIDTH, 0.0);
        if self.sessions.is_empty() {
            // Whatever tab comes next starts at the terminal's own size and must be fitted to the window.
            self.last_sessions = 0;
            self.last_cell = (0, 0);
            return;
        }
        let avail = Vec2::new((full.x - scrollbar::WIDTH).max(1.0), full.y);
        let mag = self.fit(&ctx, avail);
        let ppp = ctx.pixels_per_point();
        let scale = mag as f32 / ppp;
        let (whole, _) = ui.allocate_exact_size(full, Sense::hover());
        let area = Rect::from_min_size(whole.min, avail);
        let bar = Rect::from_min_max(Pos2::new(area.max.x, whole.min.y), whole.max);
        let response = ui.interact(area, ui.make_persistent_id("terminal-screen"), Sense::click_and_drag());
        let bar_response = ui.interact(bar, ui.make_persistent_id("terminal-scroll-bar"), Sense::click_and_drag());
        self.scroll_with_mouse(&ctx, &response, &bar_response, area, bar, self.atlas.cell_h as f32 * scale);

        let s = &self.sessions[self.active];
        let colors = Colors::by_name(&s.prefs.colors, !ui.visuals().dark_mode);
        let size = render::grid_size(&self.atlas, s.term.cols(), s.term.rows(), scale);
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0.0, colors.background);
        // Centre the grid, on a whole physical pixel so glyphs stay sharp.
        let off = ((area.size() - size) / 2.0).max(Vec2::ZERO);
        let snap = |v: f32| (v * ppp).round() / ppp;
        let origin = Pos2::new(snap(area.min.x + off.x), snap(area.min.y + off.y));
        // The line number at the top of the view: the screen's first line, less what is scrolled back.
        let view_offset = s.scroll_back().min(s.term.history_len());
        let view_top = s.term.scrolled_total() - view_offset;

        // Mouse: drag selects and copies, double-click selects and copies a word, click clears, right-click pastes.
        let (cw, ch) = (self.atlas.cell_w as f32 * scale, self.atlas.cell_h as f32 * scale);
        let (cols, rows) = (s.term.cols(), s.term.rows());
        // A cell is named by its line number (see `selection`), not its row on the screen.
        let cell_at = |pos: Pos2| -> (usize, usize) {
            let row = (((pos.y - origin.y) / ch).floor().max(0.0) as usize).min(rows - 1);
            let wide = if s.term.line_attr_at_line(view_top + row).is_double() { 2.0 } else { 1.0 };
            let col = (((pos.x - origin.x) / (cw * wide)).floor().max(0.0) as usize).min(cols - 1);
            (view_top + row, col)
        };
        if self.selection.is_some_and(|(i, _)| i != self.active) {
            self.selection = None;
        }
        let pos = response.interact_pointer_pos();
        if response.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::Text);
        }
        if let Some(pos) = pos {
            if response.double_clicked_by(egui::PointerButton::Primary) {
                let (r, c) = cell_at(pos);
                self.selection = Some((self.active, selection::word_at(&s.term, r, c)));
            } else if response.drag_started_by(egui::PointerButton::Primary) {
                self.selection = Some((self.active, Selection::at(cell_at(pos))));
            } else if response.dragged_by(egui::PointerButton::Primary) {
                if let Some((_, sel)) = self.selection.as_mut() {
                    sel.end = cell_at(pos);
                }
            } else if response.clicked_by(egui::PointerButton::Primary) {
                self.selection = None;
            }
        }
        // A finished selection (end of a drag, or a double-click on a word) is copied straight away.
        let finished = response.drag_stopped_by(egui::PointerButton::Primary) || response.double_clicked_by(egui::PointerButton::Primary);
        if finished {
            if let Some((_, sel)) = self.selection {
                let text = sel.text(&s.term);
                if !text.is_empty() && (sel.anchor != sel.end || response.double_clicked()) {
                    self.notice = Some(format!("copied {} characters", text.chars().count()));
                    ctx.copy_text(text);
                }
            }
        }
        // Right-click pastes. The clipboard arrives as a paste event, handled like Ctrl+V.
        if response.secondary_clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        }

        let t = ctx.input(|i| i.time);
        let opt = PaintOptions {
            scale,
            colors,
            color_mode: render::ColorMode {
                ansi: s.prefs.ansi_colors,
                bold_bright: s.prefs.bold_is_bright,
                light: !ui.visuals().dark_mode,
            },
            blink_on: (t * 2.0) as u64 % 2 == 0,
            cursor: true,
            selection: self.selection.map(|(_, s)| s),
            view_offset,
        };
        let missing = render::paint_screen(&painter, origin, &self.atlas, &s.term, &opt);
        paint_scroll_bar(&ui.painter_at(bar), ui.visuals(), bar, &bar_response, s.term.rows(), s.term.history_len(), view_offset);
        // Characters the font has not been asked for yet (a prompt's glyphs, say) are added.
        let fresh: Vec<char> = missing.into_iter().filter(|c| self.tried_glyphs.insert(*c)).collect();
        if !fresh.is_empty() && self.wanted.len() < 30_000 {
            self.wanted.extend(fresh);
            self.atlas_dirty = true;
        }
    }
}

/// Draw the scroll bar: a track, and once there is scroll-back a thumb showing where the view is.
fn paint_scroll_bar(painter: &egui::Painter, visuals: &egui::Visuals, bar: Rect, response: &egui::Response, rows: usize, history: usize, offset: usize) {
    painter.rect_filled(bar, 0.0, visuals.extreme_bg_color);
    if history == 0 {
        return;
    }
    let (top, height) = scrollbar::thumb(bar.height(), rows, history, offset);
    let thumb = Rect::from_min_size(Pos2::new(bar.min.x + 3.0, bar.min.y + top), Vec2::new(bar.width() - 6.0, height));
    let fill = if response.is_pointer_button_down_on() {
        visuals.widgets.active.bg_fill
    } else if response.hovered() {
        visuals.widgets.hovered.bg_fill
    } else {
        visuals.widgets.inactive.bg_fill
    };
    painter.rect_filled(thumb, 3.0, fill);
}

fn theme_of(light: bool) -> egui::ThemePreference {
    if light {
        egui::ThemePreference::Light
    } else {
        egui::ThemePreference::Dark
    }
}

/// Read a TrueType file chosen in Preferences. Empty is not an error: it means the built-in font.
fn load_ttf(path: &str) -> (Option<Vec<u8>>, Option<String>) {
    let path = path.trim().trim_matches('"');
    if path.is_empty() {
        return (None, None);
    }
    match std::fs::read(path) {
        Ok(data) => match BitmapFont::from_ttf(&data, DEFAULT_CELL.0, DEFAULT_CELL.1, ['A']) {
            Ok(_) => (Some(data), None),
            Err(e) => (None, Some(e.to_string())),
        },
        Err(e) => (None, Some(format!("{path}: {e}"))),
    }
}

/// The font drawn at `cell`: the chosen TrueType file, or the built-in typeface.
fn builtin_font(ttf: Option<&[u8]>, cell: (usize, usize), wanted: &[char]) -> BitmapFont {
    ttf.and_then(|d| BitmapFont::from_ttf(d, cell.0, cell.1, wanted.iter().copied()).ok())
        .unwrap_or_else(|| BitmapFont::builtin(cell.0, cell.1, wanted.iter().copied()))
}

/// Move a file to its new name, unless there is one under the new name already.
fn migrate_file(old: &std::path::Path, new: &std::path::Path) {
    if old.exists() && !new.exists() {
        let _ = std::fs::rename(old, new);
    }
}

/// The folder SSH keeps its files in: the user's `~/.ssh`, shared with OpenSSH.
fn ssh_dir() -> PathBuf {
    crate::ssh::default_ssh_dir().unwrap_or_else(|| config_dir().join("ssh"))
}

/// Write a file in the config folder, creating the folder if need be.
fn write_file(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)
}

/// A BDF font from `VT520_FONT` or `font.bdf` in the config folder, if there is one.
fn load_user_font(dir: &std::path::Path, notice: &mut Option<String>) -> Option<BitmapFont> {
    let path = std::env::var_os("VT520_FONT").map(PathBuf::from).unwrap_or_else(|| dir.join("font.bdf"));
    if !path.exists() {
        return None;
    }
    match BitmapFont::load_bdf(&path) {
        Ok(f) => Some(f),
        Err(e) => {
            *notice = Some(format!("font {}: {e}; using the built-in font", path.display()));
            None
        }
    }
}

/// Open `target` on a background thread, so the window stays alive while it waits. The outcome and
/// the questions the connection asks (host key, password) arrive on the returned channels. If the
/// receiver is dropped (cancelled) the connection is closed as soon as it opens.
///
/// `remembered` is the profile whose saved password should be looked up (on that thread, since the
/// system credential store can be slow or ask the user to unlock it) and handed to an SSH login.
///
/// The third result is where a password the user types is left if the login succeeds with it.
fn spawn_open(ctx: &egui::Context, target: Target, cols: u16, rows: u16, remembered: Option<(u64, Endpoint)>, term_type: String) -> (Receiver<Result<Connection, String>>, Receiver<Question>, TypedPassword) {
    let (tx, outcome) = mpsc::channel();
    let (qtx, questions) = mpsc::channel();
    let c = ctx.clone();
    let wake: Arc<dyn Fn() + Send + Sync> = {
        let c = ctx.clone();
        Arc::new(move || c.request_repaint())
    };
    let typed = TypedPassword::default();
    let mut ia = Interaction {
        ask: qtx,
        wake,
        ssh_dir: ssh_dir(),
        password: None,
        typed: Arc::clone(&typed),
    };
    std::thread::spawn(move || {
        if let Some((profile, endpoint)) = remembered {
            ia.password = secrets::load_password(&secrets::OsStore, profile, &endpoint);
        }
        let _ = tx.send(Connection::open(target, cols, rows, Some(ia), &term_type));
        c.request_repaint();
    });
    (outcome, questions, typed)
}

/// Where a login leaves the password the user typed, if it worked.
type TypedPassword = Arc<Mutex<Option<String>>>;

/// A connection being opened on a background thread.
struct Pending {
    /// The profile being opened.
    profile: u64,
    target: Target,
    /// The terminal for a new tab; none when an ended tab is being reconnected (that is `reuse`).
    term: Option<Terminal>,
    reuse: Option<usize>,
    rx: Receiver<Result<Connection, String>>,
    typed: TypedPassword,
    /// The "Save password" box of the password question was ticked.
    save_password: bool,
    /// The user cancelled a prompt, so the attempt ended without there being a failure to report.
    cancelled: bool,
    /// What the connection needs to ask (host key, password), and what is being asked now.
    questions: Receiver<Question>,
    question: Option<Question>,
    answer: String,
}

enum PanelAction {
    /// Abandon the connection attempt.
    Cancel,
    /// The answer to the current question; none means no or cancel.
    Answer(Option<String>),
}

/// Progress of a connection attempt: a spinner, or the question the connection is waiting on.
///
/// `offer` is whether to offer to remember a password (and whether that would replace a saved one):
/// a "Save password" box then goes with the password question.
fn pending_panel(ui: &mut egui::Ui, p: &mut Pending, offer: Option<bool>) -> Option<PanelAction> {
    let mut action = None;
    // Enter is the default button and Escape is Cancel or No.
    let enter = dialog::enter_pressed(ui.ctx());
    let escape = dialog::escape_pressed(ui.ctx());
    match p.question.as_ref().map(|q| (q.text.clone(), q.kind)) {
        None => {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new());
                ui.label(format!("Connecting to {}\u{2026}", p.target.label()));
            });
            dialog::buttons(ui, |ui| {
                if ui.button("Cancel").clicked() || escape {
                    action = Some(PanelAction::Cancel);
                }
            });
        }
        Some((text, kind)) => {
            // A password (not a key passphrase or a one-time code) can be remembered.
            let is_password = kind == QuestionKind::Secret && text.to_lowercase().contains("password");
            ui.label(text);
            if kind != QuestionKind::Confirm {
                let field = ui.add(egui::TextEdit::singleline(&mut p.answer).password(kind == QuestionKind::Secret).desired_width(f32::INFINITY));
                if !field.has_focus() && p.answer.is_empty() {
                    field.request_focus();
                }
            }
            if let (true, Some(replacing)) = (is_password, offer) {
                let label = if replacing { "Replace the saved password with this one" } else { "Save password" };
                ui.checkbox(&mut p.save_password, label).on_hover_text(format!("Kept in {}, not in the profile file", secrets::store_name()));
            }
            let (yes, no) = if kind == QuestionKind::Confirm { ("Yes", "No") } else { ("OK", "Cancel") };
            dialog::buttons(ui, |ui| {
                if dialog::default_button(ui, yes).clicked() || enter {
                    action = Some(PanelAction::Answer(Some(std::mem::take(&mut p.answer))));
                }
                if ui.button(no).clicked() || escape {
                    action = Some(PanelAction::Answer(None));
                }
            });
        }
    }
    action
}

impl eframe::App for App {
    fn on_exit(&mut self) {
        self.shutdown();
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.run_frame(ui, frame.info().cpu_usage);
    }
}

impl App {
    /// The window is closing.
    pub fn shutdown(&mut self) {
        winkeys::set_active(false);
        self.save_state();
    }

    /// One frame. `cost` is what the last one took to prepare and draw, in seconds, if the window loop knows (for the
    /// trace).
    pub fn run_frame(&mut self, ui: &mut egui::Ui, cost: Option<f32>) {
        let ctx = ui.ctx().clone();
        self.track_window(&ctx);
        self.track_zoom(&ctx);
        self.start_up(&ctx);
        self.handle_requests(&ctx);
        if self.wsl.poll() {
            self.add_default_wsl_profile();
        }
        self.poll_pending();
        for s in &mut self.sessions {
            s.pump();
            s.sync_scrollback();
        }
        self.collect_password_offers();
        if self.view == View::Terminal {
            self.announce_terminal_types();
        }
        // Enter in an ended SSH tab: reconnect, asking for passwords again if the host wants them.
        for i in 0..self.sessions.len() {
            if std::mem::take(&mut self.sessions[i].want_reconnect) {
                let target = self.sessions[i].target.clone();
                if Self::asks_in_terminal(&self.sessions[i].prefs, &target) {
                    let (cols, rows) = (self.sessions[i].term.cols() as u16, self.sessions[i].term.rows() as u16);
                    let (outcome, questions, typed) = spawn_open(&ctx, target, cols, rows, self.remembered(self.sessions[i].profile), self.sessions[i].prefs.term_type().to_string());
                    self.sessions[i].begin_connect(outcome, questions);
                    self.sessions[i].typed = Some(typed);
                } else if self.pending.is_none() {
                    self.start_connect(&ctx, self.sessions[i].profile, target, Some(i));
                }
            }
        }
        // Tabs that asked to go (Escape after the connection ended), and ended ones when the
        // preference says to close them.
        while let Some(i) = self.sessions.iter().position(|s| s.want_close || (s.prefs.close_on_disconnect && s.host_closed)) {
            self.sessions.remove(i);
            if i < self.active {
                self.active -= 1;
            }
            self.active = self.active.min(self.sessions.len().saturating_sub(1));
        }
        self.handle_input(&ctx);
        // In the trace, a frame that sent keys or took in data says how long since the one before and what that one cost to prepare and
        // draw (not counting any wait for vsync): where the time goes between a key and its echo.
        let now = std::time::Instant::now();
        let gap = self.last_frame.replace(now).map(|t| now.duration_since(t));
        for s in &mut self.sessions {
            if s.tracing() && std::mem::take(&mut s.busy_since_frame) {
                let ms = |d: Option<f32>| d.map_or_else(|| "?".to_string(), |v| format!("{:.1}", v * 1000.0));
                s.note(&format!("frame: {} ms since the last, the last one took {} ms", ms(gap.map(|g| g.as_secs_f32())), ms(cost)));
            }
        }

        // The strip sits directly on the screen, so the selected tab can merge into it.
        let strip = egui::Frame::new().fill(ui.visuals().panel_fill).inner_margin(egui::Margin { left: 6, right: 6, top: 4, bottom: 0 });
        egui::Panel::top("tabs").frame(strip).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.horizontal(|ui| {
                // Under the About view nothing in the strip works.
                if self.about {
                    ui.disable();
                }
                let mut go_to = false;
                let mut leave_page = false;
                // The buttons are at the right end; the Profiles page is a tab at the left end, then the + button and a
                // divider, and the open connections fill the rest.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // The light/dark switch, the zoom buttons (the same as Ctrl and + or -), the program options, and
                    // About. The row runs right to left, so About is added first.
                    if tabs::about_button(ui, self.about).clicked() {
                        self.about = true;
                    }
                    // Between the zoom buttons and About: options for the program itself.
                    if tabs::options_button(ui, self.options).clicked() {
                        self.options = true;
                    }
                    if tabs::zoom_button(ui, true).clicked() {
                        egui::gui_zoom::zoom_in(ui.ctx());
                    }
                    if tabs::zoom_button(ui, false).clicked() {
                        egui::gui_zoom::zoom_out(ui.ctx());
                    }
                    let light = !ui.visuals().dark_mode;
                    if tabs::theme_button(ui, light).clicked() {
                        self.set_light_mode(ui.ctx(), !light);
                    }
                    ui.add_space(6.0);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let page_style = tabs::TabStyle::for_window(ui);
                        let gap = std::mem::replace(&mut ui.spacing_mut().item_spacing.x, 0.0);
                        let selected = self.view == View::Profiles;
                        // The selected page's tab carries the close button.
                        let r = tabs::tab(ui, "Profiles", selected, !self.about, selected, &page_style);
                        if r.clicked {
                            go_to = true;
                        }
                        if r.closed {
                            leave_page = true;
                        }
                        // The same space (the item spacing is off) on each side of the + button: before it, and from it
                        // to the divider, whose line is in the middle of its width.
                        const AROUND_PLUS: f32 = 6.0;
                        ui.add_space(AROUND_PLUS);
                        if ui.button("+").on_hover_text("New connection").clicked() {
                            self.picker = Some(Picker::new(&self.lib, self.pages.selected));
                        }
                        ui.add(egui::Separator::default().spacing(AROUND_PLUS * 2.0));
                        ui.spacing_mut().item_spacing.x = gap;
                        egui::ScrollArea::horizontal().id_salt("tab-scroll").auto_shrink([false, true]).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let mut close = None;
                                let tab_style = tabs::TabStyle::over(ui, Colors::by_name(&self.active_prefs().colors, !ui.visuals().dark_mode).background);
                                ui.spacing_mut().item_spacing.x = 0.0;
                                for (i, s) in self.sessions.iter().enumerate() {
                                    let mut label = s.title();
                                    if !s.connected() {
                                        label.push_str(" (closed)");
                                    }
                                    let selected = self.view == View::Terminal && i == self.active;
                                    let r = tabs::tab(ui, &label, selected, !self.about, true, &tab_style);
                                    if r.clicked {
                                        self.active = i;
                                        self.view = View::Terminal;
                                    }
                                    if r.closed {
                                        close = Some(i);
                                    }
                                }
                                if let Some(i) = close {
                                    if self.sessions[i].needs_close_confirmation() {
                                        self.confirm = Some(Confirm::CloseTab(i));
                                    } else {
                                        self.close(i);
                                    }
                                }
                            });
                        });
                    });
                });
                if go_to {
                    self.view = View::Profiles;
                }
                if leave_page {
                    self.view = View::Terminal;
                }
            });
        });

        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(s) = self.sessions.get(self.active) {
                    let (row, col) = s.term.cursor();
                    let (page, _) = s.term.page_info();
                    // The VT520's Active Position Indicator: page(row,column), as in 1(24,008).
                    ui.monospace(format!("{page}({:02},{:03})  {}x{}", row + 1, col + 1, s.term.cols(), s.term.rows()));
                    if s.hold {
                        ui.colored_label(ui.visuals().warn_fg_color, "HOLD");
                    }
                    if let Some(why) = &s.status {
                        ui.colored_label(ui.visuals().error_fg_color, why);
                    }
                } else {
                    ui.label("Not connected");
                }
                if let Some(n) = &self.notice {
                    ui.separator();
                    ui.label(n);
                }
            });
        });

        // When the last tab goes (closed here, or by the host), there is nothing to show but the list.
        if self.sessions.is_empty() && self.had_sessions {
            self.view = View::Profiles;
        }
        if self.sessions.is_empty() {
            // The next tab starts at the terminal's own size and must be fitted to the window, not
            // taken for one that was already fitted.
            self.last_sessions = 0;
            self.last_cell = (0, 0);
        }
        self.had_sessions = !self.sessions.is_empty();
        self.track_title(&ctx);

        match self.view {
            // Over the top of whichever of the two was showing, which carries on underneath.
            _ if self.about => {
                let page = egui::Frame::new().fill(ui.visuals().window_fill).inner_margin(egui::Margin::same(12));
                egui::CentralPanel::default().frame(page).show(ui, |ui| self.about_body(ui));
            }
            View::Terminal => {
                // With no connection open there is no screen to paint, so the body takes the window's own colour
                // (light or dark) and not the bare black behind everything.
                let frame = if self.sessions.is_empty() { egui::Frame::new().fill(ui.visuals().window_fill) } else { egui::Frame::NONE };
                egui::CentralPanel::default().frame(frame).show(ui, |ui| self.central(ui));
            }
            View::Profiles => {
                // The page shares the selected tab's colour, so the tab and the page read as one.
                let page = egui::Frame::new().fill(ui.visuals().window_fill).inner_margin(egui::Margin::same(12));
                egui::CentralPanel::default().frame(page).show(ui, |ui| self.profiles_body(ui));
            }
        }

        self.picker_window(&ctx);
        self.list_dialogs(&ctx);
        // Set-Up opens on top of the profile's pop-up, so it is drawn after it.
        self.edit_window(&ctx);
        self.settings_window(&ctx);
        self.offer_window(&ctx);
        self.connecting_window(&ctx);
        self.check_quit(&ctx);
        self.confirm_window(&ctx);
        self.options_window(&ctx);
        self.zoom_note(&ctx);
        // Host output, key hooks, background lookups and other launches wake the window themselves (see `wake`),
        // so nothing needs polling. What is left for a timer is the blink, which changes every half second, and
        // a slow safety net. Redrawing every 50 ms as this once did kept a slow machine busy with frames
        // that showed nothing new, and the time it spent on them was time keys and echoes waited.
        let into_blink = ctx.input(|i| i.time) % 0.5;
        ctx.request_repaint_after(std::time::Duration::from_secs_f64((0.5 - into_blink).clamp(0.02, 0.25)));
    }
}
