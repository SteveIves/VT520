//! The application window: tabs of sessions, the Set-Up and Preferences windows, the status line.

use crate::dialog;
use crate::font::{wanted_characters, BitmapFont};
use crate::form::{Form, Kind};
use crate::input;
use crate::layout;
use crate::prefs::{Prefs, ResizeMode, MAX_FONT_HEIGHT, MIN_FONT_HEIGHT};
use crate::render::{self, Atlas, Colors, PaintOptions};
use crate::selection::{self, Selection};
use crate::tabs;
use crate::session::Session;
use crate::ssh::{Interaction, Question, QuestionKind};
use crate::transport::{Connection, Target};
use eframe::egui::{self, Pos2, Sense, Vec2};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use vt520_core::Terminal;
use vt520_keyboard::{LocalFunction, Style};
use vt520_setup::settings::{Settings, SetupStore, Value};
use vt520_setup::{Catalogue, Kind as SettingKind};

/// The VT520's character cell, which the built-in font is drawn at by default.
const DEFAULT_CELL: (usize, usize) = (10, 20);

fn config_base() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Directory for settings, the optional font, printer output and the trace log.
pub fn config_dir() -> PathBuf {
    config_base().join("SteveIves").join("vt520")
}

/// What fills the main area: a terminal, or one of the two settings pages.
#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Terminal,
    Setup,
    Prefs,
}

/// A question waiting for an answer before live connections are cut.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirm {
    /// Quit the application with this many connected sessions.
    Quit(usize),
    CloseTab(usize),
}

pub struct App {
    cat: Catalogue,
    store: SetupStore,
    settings_path: PathBuf,
    prefs: Prefs,
    prefs_path: PathBuf,
    /// A user-supplied BDF font; `None` means the built-in font, redrawn at whatever size fits.
    user_font: Option<BitmapFont>,
    wanted: Vec<char>,
    /// TrueType data chosen in Preferences, drawn instead of the built-in font.
    ttf: Option<Vec<u8>>,
    loaded_font_file: String,
    font_error: Option<String>,
    /// Characters already looked for in the font, so one the font lacks is not retried every frame.
    tried_glyphs: HashSet<char>,
    atlas_dirty: bool,
    selection: Option<(usize, Selection)>,
    confirm: Option<Confirm>,
    /// The user agreed to quit, so the next close request goes through.
    quit_confirmed: bool,
    atlas: Atlas,
    sessions: Vec<Session>,
    active: usize,
    view: View,
    /// The Set-Up values as they were when the Set-Up tab was opened, for "Restore settings".
    setup_snapshot: Option<Settings>,
    setup_menu: String,
    dialog: Option<Form>,
    /// A connection being opened on a background thread, started from the dialog.
    pending: Option<Pending>,
    notice: Option<String>,
    // Window fitting.
    /// Screen size in points minus the central area: what the window adds around the terminal.
    chrome: Vec2,
    /// The grid the window last imposed on the active session, and the grid last seen on it.
    last_win: (usize, usize),
    last_grid: (usize, usize),
    last_cell: (usize, usize),
    last_active: usize,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> App {
        let cat = Catalogue::load();
        let mut store = SetupStore::new(&cat);
        let dir = config_dir();
        let settings_path = dir.join("settings.json");
        let prefs_path = dir.join("prefs.json");
        let mut notice = None;
        if settings_path.exists() {
            match vt520_setup::settings::Settings::load_file(&cat, &store.factory, &settings_path) {
                Ok((s, errors)) => {
                    if !errors.is_empty() {
                        notice = Some(format!("{} saved setting(s) were ignored", errors.len()));
                    }
                    store.saved = s.clone();
                    store.current = s;
                }
                Err(e) => notice = Some(format!("could not read settings: {e}")),
            }
        }
        let prefs = Prefs::load(&prefs_path).unwrap_or_else(|e| {
            notice = Some(format!("could not read preferences: {e}"));
            Prefs::default()
        });
        // First run: write every default out so the files can be edited by hand.
        if !settings_path.exists() {
            let _ = store.saved.save_file(&settings_path);
        }
        if !prefs_path.exists() {
            let _ = prefs.save(&prefs_path);
        }
        let connections_path = dir.join("connections.json");
        if !connections_path.exists() {
            let _ = Form::default().save(&connections_path);
        }
        let user_font = load_user_font(&dir, &mut notice);
        let wanted = wanted_characters();
        let (ttf, font_error) = load_ttf(&prefs.font_file);
        let atlas = match (&user_font, &ttf) {
            (Some(f), None) => Atlas::new(&cc.egui_ctx, f),
            _ => Atlas::new(&cc.egui_ctx, &builtin_font(ttf.as_deref(), DEFAULT_CELL, &wanted)),
        };
        let loaded_font_file = prefs.font_file.clone();
        let app = App {
            cat,
            store,
            settings_path,
            prefs,
            prefs_path,
            user_font,
            wanted,
            ttf,
            loaded_font_file,
            font_error,
            tried_glyphs: HashSet::new(),
            atlas_dirty: false,
            selection: None,
            confirm: None,
            quit_confirmed: false,
            atlas,
            sessions: Vec::new(),
            active: 0,
            view: View::Terminal,
            setup_snapshot: None,
            setup_menu: "main".into(),
            dialog: None,
            pending: None,
            notice,
            chrome: Vec2::new(16.0, 90.0),
            last_win: (0, 0),
            last_grid: (0, 0),
            last_cell: (0, 0),
            last_active: 0,
        };
        app
    }

    /// Start opening a connection without blocking the window. `poll_pending` finishes the job.
    /// With `reuse`, the connection replaces the ended one in that tab instead of opening a new tab.
    fn start_connect(&mut self, ctx: &egui::Context, target: Target, reuse: Option<usize>) {
        let (term, cols, rows) = match reuse.and_then(|i| self.sessions.get(i)) {
            Some(s) => (None, s.term.cols() as u16, s.term.rows() as u16),
            None => {
                let t = Terminal::with_config(self.store.current.terminal_config());
                let (c, r) = (t.cols() as u16, t.rows() as u16);
                (Some(t), c, r)
            }
        };
        let (rx, questions) = spawn_open(ctx, target.clone(), cols, rows);
        self.pending = Some(Pending { target, term, reuse, rx, questions, question: None, answer: String::new() });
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
                self.add_session(Session::with_connection(p.target, conn, term, Style::IbmPc));
                self.dialog = None;
            }
            (Ok(conn), None, Some(i)) => {
                // The tab may have been closed or replaced while we waited; then the connection is dropped.
                if let Some(s) = self.sessions.get_mut(i).filter(|s| s.conn.is_none() && s.target == p.target) {
                    s.attach(conn);
                }
            }
            (Ok(_), None, None) => {}
            (Err(e), _, Some(i)) => {
                if let Some(s) = self.sessions.get_mut(i) {
                    s.reconnect_failed(&e);
                }
            }
            (Err(e), _, None) => {
                if let Some(d) = self.dialog.as_mut() {
                    d.error = Some(e);
                }
            }
        }
    }

    /// Whether this connection asks its questions in the terminal rather than in a dialog.
    fn asks_in_terminal(&self, target: &Target) -> bool {
        self.prefs.ssh_prompts_in_terminal && matches!(target, Target::Ssh { .. })
    }

    /// Open a tab straight away; it shows the progress and asks its questions itself.
    fn open_in_tab(&mut self, ctx: &egui::Context, target: Target) {
        let term = Terminal::with_config(self.store.current.terminal_config());
        let (outcome, questions) = spawn_open(ctx, target.clone(), term.cols() as u16, term.rows() as u16);
        self.add_session(Session::connecting(target, term, Style::IbmPc, outcome, questions));
    }

    /// Carry out what the user did in the connecting panel.
    fn apply_panel(&mut self, action: PanelAction) {
        match action {
            PanelAction::Cancel => self.pending = None,
            PanelAction::Answer(answer) => {
                if let Some(p) = self.pending.as_mut() {
                    if let Some(q) = p.question.take() {
                        let _ = q.reply.send(answer);
                    }
                    p.answer.clear();
                }
            }
        }
    }

    /// A small window for connections not started from the dialog (reconnecting a tab).
    fn connecting_window(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() {
            return;
        }
        let Some(p) = self.pending.as_mut() else { return };
        let mut action = None;
        dialog::modal(ctx, "connecting", "Connecting", |ui| {
            action = pending_panel(ui, p);
        });
        if let Some(a) = action {
            self.apply_panel(a);
        }
    }

    fn add_session(&mut self, mut s: Session) {
        s.term.set_utf8(self.prefs.utf8);
        let dir = config_dir();
        let _ = std::fs::create_dir_all(&dir);
        s.print_file = Some(dir.join("print.txt"));
        if self.prefs.trace {
            s.start_trace(&dir.join("trace.log"));
        }
        self.sessions.push(s);
        self.active = self.sessions.len() - 1;
    }

    fn close(&mut self, i: usize) {
        if i < self.sessions.len() {
            self.sessions.remove(i);
            self.active = self.active.min(self.sessions.len().saturating_sub(1));
        }
    }

    fn apply_config(&mut self) {
        let cfg = self.store.current.terminal_config();
        if let Some(s) = self.sessions.get_mut(self.active) {
            s.term.set_config(cfg);
        }
    }

    fn save_prefs(&mut self) {
        if let Err(e) = self.prefs.save(&self.prefs_path) {
            self.notice = Some(format!("could not save preferences: {e}"));
        }
    }

    /// Show a page. Opening Set-Up takes the snapshot that "Restore settings" returns to.
    fn open_view(&mut self, v: View) {
        if v == View::Setup && self.view != View::Setup {
            self.setup_snapshot = Some(self.store.current.clone());
        }
        self.view = v;
    }

    /// Set-Up changes take effect and are saved at once; there is no separate save step.
    fn autosave_setup(&mut self) {
        self.store.save();
        let _ = std::fs::create_dir_all(config_dir());
        if let Err(e) = self.store.saved.save_file(&self.settings_path) {
            self.notice = Some(format!("could not save settings: {e}"));
        }
    }

    fn local_function(&mut self, f: LocalFunction) {
        match f {
            LocalFunction::SetUp => {
                if self.view == View::Setup {
                    self.view = View::Terminal;
                } else {
                    self.open_view(View::Setup);
                }
            }
            LocalFunction::SessionForward if !self.sessions.is_empty() => self.active = (self.active + 1) % self.sessions.len(),
            LocalFunction::SessionBackward if !self.sessions.is_empty() => {
                self.active = (self.active + self.sessions.len() - 1) % self.sessions.len()
            }
            _ => {}
        }
    }

    /// A pop-up dialog is open: it is modal, so the terminal must not see the keyboard.
    fn modal_open(&self) -> bool {
        self.confirm.is_some() || self.dialog.is_some() || self.pending.is_some()
    }

    fn handle_input(&mut self, ctx: &egui::Context) {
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
                egui::Event::Paste(text) => {
                    if let Some(s) = self.sessions.get_mut(self.active) {
                        s.paste(text);
                    }
                }
                _ => rest.push(ev),
            }
        }
        let mut locals = Vec::new();
        if let Some(s) = self.sessions.get_mut(self.active) {
            for ev in input::frame_events(&rest) {
                self.selection = None;
                locals.extend(s.key(&ev));
            }
        }
        for f in locals {
            self.local_function(f);
        }
    }

    fn new_connection_window(&mut self, ctx: &egui::Context) {
        let waiting = self.pending.is_some();
        let Some(d) = self.dialog.as_mut() else { return };
        // Enter connects (the default button) and Escape cancels. While a connection is being
        // opened the progress panel takes those keys instead.
        let (enter, escape) = if waiting { (false, false) } else { (dialog::enter_pressed(ctx), dialog::escape_pressed(ctx)) };
        let mut connect = enter;
        let mut cancel = escape;
        let mut panel = None;
        dialog::modal(ctx, "new-connection", "New connection", |ui| {
            // The entries are locked while a connection is being opened.
            ui.add_enabled_ui(!waiting, |ui| {
            let was = d.kind;
            ui.horizontal(|ui| {
                ui.selectable_value(&mut d.kind, Kind::Ssh, "SSH");
                ui.selectable_value(&mut d.kind, Kind::Telnet, "Telnet");
                ui.selectable_value(&mut d.kind, Kind::Serial, "Serial");
                ui.selectable_value(&mut d.kind, Kind::Local, "Local");
            });
            if d.kind != was {
                // An error belongs to the connection type it came from.
                d.error = None;
            }
            let kind = d.kind;
            egui::Grid::new("new-conn").num_columns(2).show(ui, |ui| match kind {
                Kind::Local => {
                    ui.label("Program");
                    ui.text_edit_singleline(&mut d.local.command).on_hover_text("Empty: your default shell");
                    ui.end_row();
                }
                Kind::Ssh => {
                    ui.label("User");
                    ui.text_edit_singleline(&mut d.ssh.user);
                    ui.end_row();
                    host_and_port(ui, &mut d.ssh.host, &mut d.ssh.port, "Default 22");
                }
                Kind::Telnet => host_and_port(ui, &mut d.telnet.host, &mut d.telnet.port, "Default 23"),
                Kind::Serial => {
                    ui.label("Port");
                    ui.text_edit_singleline(&mut d.serial.port);
                    ui.end_row();
                    ui.label("Baud");
                    ui.text_edit_singleline(&mut d.serial.baud);
                    ui.end_row();
                }
            });
            });
            if let Some(e) = &d.error {
                ui.colored_label(egui::Color32::LIGHT_RED, e);
            }
            if let Some(p) = self.pending.as_mut() {
                panel = pending_panel(ui, p);
            } else {
                dialog::buttons(ui, |ui| {
                    if dialog::default_button(ui, "Connect").clicked() {
                        connect = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            }
        });
        if let Some(a) = panel {
            self.apply_panel(a);
        } else if connect {
            match d.target() {
                Ok(t) => {
                    // Remember what was entered, whether or not the connection succeeds.
                    let _ = d.save(&config_dir().join("connections.json"));
                    d.error = None;
                    if self.asks_in_terminal(&t) {
                        self.open_in_tab(ctx, t);
                        self.dialog = None;
                    } else {
                        self.start_connect(ctx, t, None);
                    }
                }
                Err(e) => d.error = Some(e),
            }
        } else if cancel {
            // Cancelling also keeps what was typed.
            let _ = d.save(&config_dir().join("connections.json"));
            self.dialog = None;
            self.pending = None;
        }
    }

    /// The Set-Up tab's body. Changes apply to the active session and are saved at once.
    /// "Restore settings" returns to how things were when the tab was opened.
    fn setup_body(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        let mut action: Option<String> = None;
        let mut menus: Vec<String> = Vec::new();
        for s in self.cat.in_scope() {
            if !menus.contains(&s.menu) {
                menus.push(s.menu.clone());
            }
        }
        // The Modem tab and the serial line settings only mean something for a serial connection.
        let serial = self.sessions.get(self.active).is_some_and(|s| matches!(s.target, Target::Serial { .. }));
        if !serial && serial_only_menu(&self.setup_menu) {
            self.setup_menu = "main".into();
        }
        let style = tabs::TabStyle::for_window(ui);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.horizontal_wrapped(|ui| {
                for m in &menus {
                    let enabled = serial || !serial_only_menu(m);
                    let r = tabs::tab(ui, &m.replace('_', " "), self.setup_menu == *m, enabled, false, &style);
                    if r.clicked {
                        self.setup_menu = m.clone();
                    }
                    if !enabled {
                        if let Some(resp) = r.response {
                            resp.on_hover_text("Serial connections only");
                        }
                    }
                }
            });
        });
        ui.add_space(8.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for s in self.cat.in_scope().filter(|s| s.menu == self.setup_menu && !hidden_setting(&s.id)) {
                ui.add_enabled_ui(serial || !serial_only_setting(&s.id), |ui| match s.kind {
                    SettingKind::Bool => {
                        let mut v = self.store.current.get_bool(&s.id).unwrap_or(false);
                        if ui.checkbox(&mut v, &s.label).changed() && self.store.current.set(&self.cat, &s.id, v).is_ok() {
                            changed = true;
                        }
                    }
                    SettingKind::Enum => {
                        let cur = self.store.current.get_text(&s.id).unwrap_or("").to_string();
                        ui.horizontal(|ui| {
                            ui.label(&s.label);
                            egui::ComboBox::from_id_salt(&s.id).selected_text(cur.clone()).show_ui(ui, |ui| {
                                for c in &s.choices {
                                    if ui.selectable_label(&cur == c, c).clicked()
                                        && self.store.current.set(&self.cat, &s.id, c.as_str()).is_ok()
                                    {
                                        changed = true;
                                    }
                                }
                            });
                        });
                    }
                    SettingKind::Text => {
                        let mut v = self.store.current.get_text(&s.id).unwrap_or("").to_string();
                        ui.horizontal(|ui| {
                            ui.label(&s.label);
                            if ui.text_edit_singleline(&mut v).changed()
                                && self.store.current.set(&self.cat, &s.id, Value::Text(v)).is_ok()
                            {
                                changed = true;
                            }
                        });
                    }
                    SettingKind::Action => {
                        let hover = if s.id == "restore_settings" {
                            "Go back to the settings as they were when this tab was opened"
                        } else {
                            ""
                        };
                        if ui.button(&s.label).on_hover_text(hover).clicked() {
                            action = Some(s.id.clone());
                        }
                    }
                    SettingKind::Dialog | SettingKind::Group => {
                        ui.label(format!("{} (not editable here yet)", s.label));
                    }
                })
                .response
                .on_disabled_hover_text("Serial connections only");
            }
        });
        match action.as_deref() {
            Some("clear_display") => {
                if let Some(s) = self.sessions.get_mut(self.active) {
                    s.term.feed(b"\x1b[2J\x1b[H");
                }
            }
            Some("reset_session") => {
                if let Some(s) = self.sessions.get_mut(self.active) {
                    s.local(LocalFunction::HardReset);
                }
            }
            Some("restore_settings") => {
                if let Some(snapshot) = self.setup_snapshot.clone() {
                    self.store.current = snapshot;
                    changed = true;
                }
            }
            Some("restore_factory_defaults") => {
                self.store.restore_factory();
                changed = true;
            }
            _ => {}
        }
        if changed {
            self.apply_config();
            self.autosave_setup();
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
                }
            }
        }
    }

    /// The Preferences tab's body. Every change is saved at once.
    fn prefs_body(&mut self, ui: &mut egui::Ui) {
        let before = self.prefs.clone();
        let has_user_font = self.user_font.is_some();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.strong("When the window is resized");
            ui.radio_value(&mut self.prefs.resize, ResizeMode::ScaleFont, "Scale the font to fill the window");
            ui.radio_value(&mut self.prefs.resize, ResizeMode::ChangeSize, "Change the number of rows and columns");
            if self.prefs.resize == ResizeMode::ChangeSize {
                ui.indent("fixed-font", |ui| {
                    if has_user_font {
                        ui.horizontal(|ui| {
                            ui.label("Font magnification");
                            ui.add(egui::DragValue::new(&mut self.prefs.bdf_scale).range(1..=6));
                        });
                    } else {
                        ui.horizontal(|ui| {
                            ui.label("Font height (pixels)");
                            ui.add(egui::DragValue::new(&mut self.prefs.font_height).range(MIN_FONT_HEIGHT..=MAX_FONT_HEIGHT));
                        });
                    }
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Screen colour");
                egui::ComboBox::from_id_salt("colors").selected_text(self.prefs.colors.clone()).show_ui(ui, |ui| {
                    for c in ["white", "green", "amber"] {
                        ui.selectable_value(&mut self.prefs.colors, c.to_string(), c);
                    }
                });
            });
            ui.separator();
            ui.strong("Font");
            ui.horizontal(|ui| {
                ui.label("TrueType file");
                ui.add(egui::TextEdit::singleline(&mut self.prefs.font_file).desired_width(260.0).hint_text("empty: built-in font"));
            });
            ui.small("A monospace font, e.g. a Nerd Font for Oh My Posh prompts. Windows keeps yours in %LOCALAPPDATA%/Microsoft/Windows/Fonts.");
            if let Some(e) = &self.font_error {
                ui.colored_label(egui::Color32::LIGHT_RED, e);
            }
            ui.separator();
            ui.strong("Text encoding");
            ui.checkbox(&mut self.prefs.utf8, "Decode host text as UTF-8");
            ui.small(
                "Bytes that are not valid UTF-8 are still shown as VT520 8-bit text, so older hosts keep working. \
                 Turn it off for a host that uses accented characters and where you type them: with it on, \
                 typed accents are sent as UTF-8.",
            );
            ui.separator();
            ui.strong("Connections");
            ui.checkbox(&mut self.prefs.close_on_disconnect, "Close a tab when the host closes its connection");
            ui.small("Otherwise the tab stays open showing the end of the session; press Enter in it to reconnect or Escape to close it. Applies to shells and serial ports ending too.");
            ui.checkbox(&mut self.prefs.ssh_prompts_in_terminal, "Ask for SSH passwords and host keys in the terminal");
            ui.small("Like PuTTY: the tab opens at once and the prompts appear in it. Otherwise a dialog asks. Escape or Ctrl+C cancels a prompt.");
            ui.separator();
            ui.checkbox(&mut self.prefs.trace, "Log host traffic (for new connections)");
            ui.small(format!("Written to {}", config_dir().join("trace.log").display()));
            ui.separator();
            ui.small(format!("VT520 version {}", crate::VERSION));
            ui.small(match &self.user_font {
                Some(_) => "Font: user BDF file".to_string(),
                None => format!("Font: built-in. Put a BDF file at {} to use it.", config_dir().join("font.bdf").display()),
            });
        });
        if self.prefs != before {
            self.save_prefs();
        }
        if self.prefs.utf8 != before.utf8 {
            // The one UTF-8 setting governs every open tab as well as new ones.
            for s in &mut self.sessions {
                s.term.set_utf8(self.prefs.utf8);
            }
        }
        if self.prefs.font_file != self.loaded_font_file {
            self.loaded_font_file = self.prefs.font_file.clone();
            let (ttf, err) = load_ttf(&self.prefs.font_file);
            self.ttf = ttf;
            self.font_error = err;
            self.atlas_dirty = true;
        }
    }

    /// Decide the cell size for the active session, keep the atlas in step with it and, in
    /// "change size" mode, keep window and terminal sizes in agreement. Returns how many physical
    /// pixels each pixel of the atlas's glyphs is drawn as.
    fn fit(&mut self, ctx: &egui::Context, avail: Vec2) -> usize {
        let ppp = ctx.pixels_per_point();
        let avail_px = avail * ppp;
        let (cols, rows) = {
            let t = &self.sessions[self.active].term;
            (t.cols(), t.rows())
        };
        let change = self.prefs.resize == ResizeMode::ChangeSize;
        let bdf = if self.ttf.is_some() { None } else { self.user_font.as_ref() };
        let (cell, mag) = match bdf {
            None => {
                let c = if change {
                    layout::builtin_cell(self.prefs.font_height)
                } else {
                    layout::fit_builtin_cell(avail_px.x, avail_px.y, cols, rows)
                };
                (c, 1)
            }
            Some(f) => {
                let c = (f.cell_w, f.cell_h);
                (c, if change { self.prefs.bdf_scale } else { layout::fit_int_scale(avail_px.x, avail_px.y, c, cols, rows) })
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

        if self.active != self.last_active || drawn != self.last_cell {
            self.last_active = self.active;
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

    fn central(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let avail = ui.available_size();
        self.chrome = ctx.content_rect().size() - avail;
        if self.sessions.is_empty() {
            return;
        }
        let mag = self.fit(&ctx, avail);
        let ppp = ctx.pixels_per_point();
        let s = &self.sessions[self.active];
        let colors = Colors::by_name(&self.prefs.colors);
        let scale = mag as f32 / ppp;
        let size = render::grid_size(&self.atlas, s.term.cols(), s.term.rows(), scale);
        let (area, response) = ui.allocate_exact_size(avail, Sense::click_and_drag());
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0.0, colors.background);
        // Centre the grid, on a whole physical pixel so glyphs stay sharp.
        let off = ((area.size() - size) / 2.0).max(Vec2::ZERO);
        let snap = |v: f32| (v * ppp).round() / ppp;
        let origin = Pos2::new(snap(area.min.x + off.x), snap(area.min.y + off.y));

        // Mouse: drag selects and copies, double-click selects and copies a word, click clears, right-click pastes.
        let (cw, ch) = (self.atlas.cell_w as f32 * scale, self.atlas.cell_h as f32 * scale);
        let (cols, rows) = (s.term.cols(), s.term.rows());
        let cell_at = |pos: Pos2| -> (usize, usize) {
            let row = (((pos.y - origin.y) / ch).floor().max(0.0) as usize).min(rows - 1);
            let wide = if s.term.line_attr(row).is_double() { 2.0 } else { 1.0 };
            let col = (((pos.x - origin.x) / (cw * wide)).floor().max(0.0) as usize).min(cols - 1);
            (row, col)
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
            blink_on: (t * 2.0) as u64 % 2 == 0,
            cursor: true,
            selection: self.selection.map(|(_, s)| s),
        };
        let missing = render::paint_screen(&painter, origin, &self.atlas, &s.term, &opt);
        // Characters the font has not been asked for yet (a prompt's glyphs, say) are added.
        let fresh: Vec<char> = missing.into_iter().filter(|c| self.tried_glyphs.insert(*c)).collect();
        if !fresh.is_empty() && self.wanted.len() < 30_000 {
            self.wanted.extend(fresh);
            self.atlas_dirty = true;
        }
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

/// The host and port rows shared by SSH and Telnet.
fn host_and_port(ui: &mut egui::Ui, host: &mut String, port: &mut String, port_hint: &str) {
    ui.label("Host");
    ui.text_edit_singleline(host);
    ui.end_row();
    ui.label("Port");
    ui.text_edit_singleline(port).on_hover_text(port_hint);
    ui.end_row();
}

/// Catalogue entries the Set-Up tab leaves out: saving is automatic, and the tab has its own close.
fn hidden_setting(id: &str) -> bool {
    matches!(id, "save_settings" | "exit_setup")
}

/// The Set-Up menu that only applies to serial connections.
fn serial_only_menu(menu: &str) -> bool {
    menu == "modem"
}

/// Settings of the serial line itself, as opposed to terminal behaviour that applies to any
/// connection (local echo, answerback, flow control and so on).
fn serial_only_setting(id: &str) -> bool {
    matches!(id, "comm_port_select" | "comm_word_size" | "comm_parity" | "comm_stop_bits" | "transmit_speed" | "receive_speed")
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
fn spawn_open(ctx: &egui::Context, target: Target, cols: u16, rows: u16) -> (Receiver<Result<Connection, String>>, Receiver<Question>) {
    let (tx, outcome) = mpsc::channel();
    let (qtx, questions) = mpsc::channel();
    let c = ctx.clone();
    let wake: Arc<dyn Fn() + Send + Sync> = {
        let c = ctx.clone();
        Arc::new(move || c.request_repaint())
    };
    let ia = Interaction { ask: qtx, wake, ssh_dir: crate::ssh::default_ssh_dir().unwrap_or_else(|| config_dir().join("ssh")) };
    std::thread::spawn(move || {
        let _ = tx.send(Connection::open(target, cols, rows, Some(ia)));
        c.request_repaint();
    });
    (outcome, questions)
}

/// A connection being opened on a background thread.
struct Pending {
    target: Target,
    /// The terminal for a new tab; none when an ended tab is being reconnected (that is `reuse`).
    term: Option<Terminal>,
    reuse: Option<usize>,
    rx: Receiver<Result<Connection, String>>,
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
fn pending_panel(ui: &mut egui::Ui, p: &mut Pending) -> Option<PanelAction> {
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
            ui.label(text);
            if kind != QuestionKind::Confirm {
                let field = ui.add(egui::TextEdit::singleline(&mut p.answer).password(kind == QuestionKind::Secret).desired_width(f32::INFINITY));
                if !field.has_focus() && p.answer.is_empty() {
                    field.request_focus();
                }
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
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_pending();
        for s in &mut self.sessions {
            s.pump();
        }
        // Enter in an ended SSH tab: reconnect, asking for passwords again if the host wants them.
        for i in 0..self.sessions.len() {
            if std::mem::take(&mut self.sessions[i].want_reconnect) {
                let target = self.sessions[i].target.clone();
                if self.asks_in_terminal(&target) {
                    let (cols, rows) = (self.sessions[i].term.cols() as u16, self.sessions[i].term.rows() as u16);
                    let (outcome, questions) = spawn_open(&ctx, target, cols, rows);
                    self.sessions[i].begin_connect(outcome, questions);
                } else if self.pending.is_none() {
                    self.start_connect(&ctx, target, Some(i));
                }
            }
        }
        // Tabs that asked to go (Escape after the connection ended), and ended ones when the
        // preference says to close them.
        let close_ended = self.prefs.close_on_disconnect;
        while let Some(i) = self.sessions.iter().position(|s| s.want_close || (close_ended && s.host_closed)) {
            self.sessions.remove(i);
            if i < self.active {
                self.active -= 1;
            }
            self.active = self.active.min(self.sessions.len().saturating_sub(1));
        }
        self.handle_input(&ctx);

        // The strip sits directly on the screen, so the selected tab can merge into it.
        let strip = egui::Frame::new().fill(ui.visuals().panel_fill).inner_margin(egui::Margin { left: 6, right: 6, top: 4, bottom: 0 });
        egui::Panel::top("tabs").frame(strip).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.horizontal(|ui| {
                let mut go_to = None;
                let mut leave_page = false;
                // Set-Up and Preferences are tabs at the right end; connections fill the rest.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let page_style = tabs::TabStyle::for_window(ui);
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for (view, label) in [(View::Prefs, "Preferences"), (View::Setup, "Set-Up")] {
                        let selected = self.view == view;
                        // The selected page's tab carries the close button.
                        let r = tabs::tab(ui, label, selected, true, selected, &page_style);
                        if r.clicked {
                            go_to = Some(view);
                        }
                        if r.closed {
                            leave_page = true;
                        }
                    }
                    ui.separator();
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        egui::ScrollArea::horizontal().id_salt("tab-scroll").auto_shrink([false, true]).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui.button("+").on_hover_text("New connection").clicked() {
                                    self.dialog = Some(Form::load(&config_dir().join("connections.json")));
                                }
                                let mut close = None;
                                let tab_style = tabs::TabStyle::over(ui, Colors::by_name(&self.prefs.colors).background);
                                ui.spacing_mut().item_spacing.x = 0.0;
                                for (i, s) in self.sessions.iter().enumerate() {
                                    let mut label = s.title();
                                    if !s.connected() {
                                        label.push_str(" (closed)");
                                    }
                                    let selected = self.view == View::Terminal && i == self.active;
                                    let r = tabs::tab(ui, &label, selected, true, true, &tab_style);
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
                if let Some(v) = go_to {
                    self.open_view(v);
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
                        ui.colored_label(egui::Color32::YELLOW, "HOLD");
                    }
                    if let Some(why) = &s.status {
                        ui.colored_label(egui::Color32::LIGHT_RED, why);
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

        match self.view {
            View::Terminal => {
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.central(ui));
            }
            View::Setup | View::Prefs => {
                // The page shares the selected tab's colour, so the tab and the page read as one.
                let page = egui::Frame::new().fill(ui.visuals().window_fill).inner_margin(egui::Margin::same(12));
                egui::CentralPanel::default().frame(page).show(ui, |ui| {
                    if self.view == View::Setup {
                        self.setup_body(ui);
                    } else {
                        self.prefs_body(ui);
                    }
                });
            }
        }

        self.new_connection_window(&ctx);
        self.connecting_window(&ctx);
        self.check_quit(&ctx);
        self.confirm_window(&ctx);
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_only_ids_exist_in_the_catalogue() {
        let cat = Catalogue::load();
        for id in ["comm_port_select", "comm_word_size", "comm_parity", "comm_stop_bits", "transmit_speed", "receive_speed"] {
            let st = cat.get(id).unwrap_or_else(|| panic!("{id} is not in the catalogue"));
            assert!(serial_only_setting(id) && st.menu == "communication");
        }
        // Behaviour that applies to every connection stays available.
        for id in ["local_echo", "answerback_message", "transmit_flow_control", "half_duplex"] {
            assert!(!serial_only_setting(id));
        }
        assert!(cat.settings.iter().filter(|s| s.menu == "modem").count() > 0 && serial_only_menu("modem"));
        for id in ["save_settings", "exit_setup"] {
            assert!(cat.get(id).is_some() && hidden_setting(id), "{id} should exist and be hidden");
        }
        assert!(cat.get("restore_settings").is_some() && !hidden_setting("restore_settings"));
    }
}
