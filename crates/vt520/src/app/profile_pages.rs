//! The Profiles page (the list of saved profiles and the editor for one of them, or for the
//! defaults new ones start from) and the pop-up that opens a connection from a profile in a new tab.

use super::*;
use crate::profiles::Endpoint;
use crate::settings_ui::{self, PrefsInfo};
use eframe::egui::{Key, Modifiers};

/// What the Profiles page is editing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EditTarget {
    Profile(u64),
    /// The Set-Up values and Preferences that new profiles start from.
    Defaults,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Details,
    SetUp,
    Prefs,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    List,
    Edit(EditTarget, Section),
}

/// A pop-up opened from the list.
pub enum ListDialog {
    New { name: String, kind: Kind, error: Option<String>, fresh: bool },
    Rename { id: u64, name: String, error: Option<String>, fresh: bool },
}

pub struct PageState {
    pub page: Page,
    /// The row picked in the list.
    pub selected: Option<u64>,
    pub dialog: Option<ListDialog>,
    setup_menu: String,
    /// The Set-Up values as they were when the Set-Up page was opened, for "Restore settings".
    snapshot: Option<(EditTarget, Settings)>,
    /// The TrueType file last checked on the Preferences page, and why it cannot be used.
    font_check: (String, Option<String>),
}

impl Default for PageState {
    fn default() -> Self {
        PageState { page: Page::List, selected: None, dialog: None, setup_menu: "main".into(), snapshot: None, font_check: (String::new(), None) }
    }
}

/// The pop-up the + button opens: pick a profile to open a connection from in a new tab.
pub struct Picker {
    pub selected: Option<u64>,
    pub error: Option<String>,
}

impl Picker {
    pub fn new(lib: &Library, prefer: Option<u64>) -> Picker {
        let selected = prefer.filter(|&id| lib.profile(id).is_some()).or_else(|| lib.profiles.first().map(|p| p.id));
        Picker { selected, error: None }
    }
}

/// What the buttons above the list asked for.
enum ListAction {
    New,
    Edit(u64),
    Rename(u64),
    Copy(u64),
    Delete(u64),
    Connect(u64),
    Defaults(Section),
}

impl App {
    pub(super) fn profiles_body(&mut self, ui: &mut egui::Ui) {
        match self.pages.page {
            Page::List => self.list_page(ui),
            Page::Edit(target, section) => self.edit_page(ui, target, section),
        }
    }

    fn save_profiles(&mut self) {
        if let Err(e) = write_file(&self.profiles_path, &self.lib.profiles_to_json(&self.factory)) {
            self.notice = Some(format!("could not save profiles: {e}"));
        }
    }

    /// Save wherever `target` is kept: its entry in the profiles file, or the defaults files.
    fn save_setup(&mut self, target: EditTarget) {
        match target {
            EditTarget::Profile(_) => self.save_profiles(),
            EditTarget::Defaults => {
                if let Err(e) = self.lib.default_setup.save_file(&self.settings_path) {
                    self.notice = Some(format!("could not save settings: {e}"));
                }
            }
        }
    }

    fn save_prefs(&mut self, target: EditTarget) {
        match target {
            EditTarget::Profile(_) => self.save_profiles(),
            EditTarget::Defaults => {
                if let Err(e) = self.lib.default_prefs.save(&self.prefs_path) {
                    self.notice = Some(format!("could not save preferences: {e}"));
                }
            }
        }
    }

    /// Open tabs follow edits to the profile they came from. (New profiles start from the
    /// defaults; editing those changes nothing that is already open or saved.)
    fn apply_setup(&mut self, target: EditTarget) {
        if let EditTarget::Profile(id) = target {
            let cfg = self.lib.setup(id).terminal_config();
            for s in self.sessions.iter_mut().filter(|s| s.profile == id) {
                s.term.set_config(cfg.clone());
            }
        }
    }

    fn apply_prefs(&mut self, target: EditTarget) {
        if let EditTarget::Profile(id) = target {
            let Some(prefs) = self.lib.profile(id).map(|p| p.prefs.clone()) else { return };
            for s in self.sessions.iter_mut().filter(|s| s.profile == id) {
                s.term.set_utf8(prefs.utf8);
                s.prefs = prefs.clone();
            }
        }
    }

    pub(super) fn delete_profile(&mut self, id: u64) {
        self.lib.remove(id);
        // Tabs opened from it stay open, no longer tied to anything.
        for s in self.sessions.iter_mut().filter(|s| s.profile == id) {
            s.profile = 0;
        }
        if self.pages.selected == Some(id) {
            self.pages.selected = None;
        }
        if matches!(self.pages.page, Page::Edit(EditTarget::Profile(p), _) if p == id) {
            self.pages.page = Page::List;
        }
        self.save_profiles();
    }

    fn list_page(&mut self, ui: &mut egui::Ui) {
        if self.pages.selected.is_none_or(|id| self.lib.profile(id).is_none()) {
            self.pages.selected = self.lib.profiles.first().map(|p| p.id);
        }
        let mut selected = self.pages.selected;
        let mut action: Option<ListAction> = None;
        ui.strong("Profiles");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button("New\u{2026}").clicked() {
                action = Some(ListAction::New);
            }
            ui.add_enabled_ui(selected.is_some(), |ui| {
                let id = selected.unwrap_or(0);
                if ui.button("Edit\u{2026}").on_hover_text("Change what this profile connects to, its Set-Up and its Preferences").clicked() {
                    action = Some(ListAction::Edit(id));
                }
                if ui.button("Rename\u{2026}").clicked() {
                    action = Some(ListAction::Rename(id));
                }
                if ui.button("Copy").clicked() {
                    action = Some(ListAction::Copy(id));
                }
                if ui.button("Delete").clicked() {
                    action = Some(ListAction::Delete(id));
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let id = selected.unwrap_or(0);
                if ui.add_enabled_ui(selected.is_some(), |ui| dialog::default_button(ui, "Connect")).inner.clicked() {
                    action = Some(ListAction::Connect(id));
                }
            });
        });
        ui.separator();
        let room = (ui.available_height() - 58.0).max(80.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(room).show(ui, |ui| {
            if self.lib.profiles.is_empty() {
                ui.label("There are no profiles. Choose New to add one.");
                return;
            }
            const COLUMNS: [f32; 3] = [0.0, 0.34, 0.5];
            table_row(ui, false, &[(COLUMNS[0], "Name"), (COLUMNS[1], "Type"), (COLUMNS[2], "Connects to")], true, false);
            for p in &self.lib.profiles {
                let summary = p.endpoint.summary(&p.setup);
                let cells = [(COLUMNS[0], p.name.as_str()), (COLUMNS[1], p.endpoint.kind().label()), (COLUMNS[2], summary.as_str())];
                let r = table_row(ui, selected == Some(p.id), &cells, false, true);
                if r.clicked() {
                    selected = Some(p.id);
                }
                if r.double_clicked() {
                    action = Some(ListAction::Connect(p.id));
                }
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Defaults for new profiles:");
            if ui.button("Set-Up\u{2026}").clicked() {
                action = Some(ListAction::Defaults(Section::SetUp));
            }
            if ui.button("Preferences\u{2026}").clicked() {
                action = Some(ListAction::Defaults(Section::Prefs));
            }
        });
        self.pages.selected = selected;
        let ctx = ui.ctx().clone();
        match action {
            None => {}
            Some(ListAction::New) => {
                self.pages.dialog = Some(ListDialog::New { name: String::new(), kind: Kind::Ssh, error: None, fresh: true });
            }
            Some(ListAction::Edit(id)) => self.open_edit(EditTarget::Profile(id), Section::Details),
            Some(ListAction::Rename(id)) => {
                if let Some(p) = self.lib.profile(id) {
                    self.pages.dialog = Some(ListDialog::Rename { id, name: p.name.clone(), error: None, fresh: true });
                }
            }
            Some(ListAction::Copy(id)) => {
                if let Some(new) = self.lib.duplicate(id) {
                    self.pages.selected = Some(new);
                    self.save_profiles();
                }
            }
            Some(ListAction::Delete(id)) => self.confirm = Some(Confirm::DeleteProfile(id)),
            Some(ListAction::Connect(id)) => {
                self.pages.selected = Some(id);
                self.picker = Some(Picker { selected: Some(id), error: None });
                self.connect_profile(&ctx, id);
            }
            Some(ListAction::Defaults(section)) => self.open_edit(EditTarget::Defaults, section),
        }
    }

    fn edit_page(&mut self, ui: &mut egui::Ui, target: EditTarget, section: Section) {
        let name = match target {
            EditTarget::Profile(id) => match self.lib.profile(id) {
                Some(p) => p.name.clone(),
                None => {
                    self.pages.page = Page::List;
                    return;
                }
            },
            EditTarget::Defaults => "Defaults for new profiles".to_string(),
        };
        let sections: &[(Section, &str)] = match target {
            EditTarget::Profile(_) => &[(Section::Details, "Details"), (Section::SetUp, "Set-Up"), (Section::Prefs, "Preferences")],
            EditTarget::Defaults => &[(Section::SetUp, "Set-Up"), (Section::Prefs, "Preferences")],
        };
        let section = if sections.iter().any(|(s, _)| *s == section) { section } else { sections[0].0 };
        let mut next = section;
        let mut back = false;
        ui.horizontal(|ui| {
            if ui.button("\u{2190} Profiles").clicked() {
                back = true;
            }
            ui.strong(&name);
        });
        ui.add_space(6.0);
        let style = tabs::TabStyle::for_window(ui);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.horizontal(|ui| {
                for (s, label) in sections {
                    if tabs::tab(ui, label, *s == section, true, false, &style).clicked {
                        next = *s;
                    }
                }
            });
        });
        ui.add_space(8.0);
        if back {
            self.pages.snapshot = None;
            self.pages.page = Page::List;
            return;
        }

        let (mut setup_changed, mut prefs_changed, mut endpoint_changed) = (false, false, false);
        {
            let App { cat, lib, pages, factory, sessions, active, user_font, .. } = self;
            // Which tab, if any, is open from this profile: the buttons that act on the screen need it.
            let live = matches!(target, EditTarget::Profile(id) if sessions.get(*active).is_some_and(|s| s.profile == id));
            match (section, target) {
                (Section::Details, EditTarget::Profile(id)) => {
                    if let Some(p) = lib.profile_mut(id) {
                        let out = settings_ui::details_page(ui, cat, &mut p.endpoint, &mut p.setup);
                        endpoint_changed = out.endpoint;
                        setup_changed = out.setup;
                    }
                }
                (Section::Details, EditTarget::Defaults) => {}
                (Section::SetUp, _) => {
                    let (setup, serial) = match target {
                        EditTarget::Profile(id) => match lib.profile_mut(id) {
                            Some(p) => (&mut p.setup, matches!(p.endpoint, Endpoint::Serial { .. })),
                            None => return,
                        },
                        EditTarget::Defaults => (&mut lib.default_setup, true),
                    };
                    if pages.snapshot.as_ref().map(|(t, _)| *t) != Some(target) {
                        pages.snapshot = Some((target, setup.clone()));
                    }
                    let out = settings_ui::setup_page(ui, cat, setup, &mut pages.setup_menu, serial, live);
                    setup_changed = out.changed;
                    match out.action.as_deref() {
                        Some("clear_display") => {
                            if let Some(s) = sessions.get_mut(*active) {
                                s.term.feed(b"\x1b[2J\x1b[H");
                            }
                        }
                        Some("reset_session") => {
                            if let Some(s) = sessions.get_mut(*active) {
                                s.local(LocalFunction::HardReset);
                            }
                        }
                        Some("restore_settings") => {
                            if let Some((_, snapshot)) = &pages.snapshot {
                                *setup = snapshot.clone();
                                setup_changed = true;
                            }
                        }
                        Some("restore_factory_defaults") => {
                            *setup = factory.clone();
                            setup_changed = true;
                        }
                        _ => {}
                    }
                }
                (Section::Prefs, _) => {
                    let prefs = match target {
                        EditTarget::Profile(id) => match lib.profile_mut(id) {
                            Some(p) => &mut p.prefs,
                            None => return,
                        },
                        EditTarget::Defaults => &mut lib.default_prefs,
                    };
                    if pages.font_check.0 != prefs.font_file {
                        pages.font_check = (prefs.font_file.clone(), load_ttf(&prefs.font_file).1);
                    }
                    let info = PrefsInfo {
                        has_user_font: user_font.is_some(),
                        font_error: pages.font_check.1.clone(),
                        trace_path: config_dir().join("trace.log").display().to_string(),
                        font_note: match user_font {
                            Some(_) => "Font: user BDF file".to_string(),
                            None => format!("Font: built-in. Put a BDF file at {} to use it.", config_dir().join("font.bdf").display()),
                        },
                    };
                    prefs_changed = settings_ui::prefs_page(ui, prefs, &info);
                }
            }
        }
        if endpoint_changed {
            self.save_profiles();
        }
        if setup_changed {
            self.apply_setup(target);
            self.save_setup(target);
        }
        if prefs_changed {
            self.apply_prefs(target);
            self.save_prefs(target);
        }
        if next != section {
            self.pages.page = Page::Edit(target, next);
        }
    }

    /// The New and Rename pop-ups of the list.
    pub(super) fn list_dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.pages.dialog.take() else { return };
        let mut ok = dialog::enter_pressed(ctx);
        let mut cancel = dialog::escape_pressed(ctx);
        let (title, verb) = match d {
            ListDialog::New { .. } => ("New profile", "Create"),
            ListDialog::Rename { .. } => ("Rename profile", "Rename"),
        };
        dialog::modal(ctx, "list-dialog", title, |ui| {
            let (name, error, fresh, mut kind) = match &mut d {
                ListDialog::New { name, error, fresh, kind } => (name, &*error, fresh, Some(kind)),
                ListDialog::Rename { name, error, fresh, .. } => (name, &*error, fresh, None),
            };
            egui::Grid::new("list-dialog-grid").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("Name");
                let field = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
                if std::mem::take(fresh) {
                    field.request_focus();
                }
                ui.end_row();
                if let Some(kind) = kind.as_mut() {
                    ui.label("Type");
                    ui.horizontal(|ui| {
                        for k in Kind::ALL {
                            ui.selectable_value(&mut **kind, k, k.label());
                        }
                    });
                    ui.end_row();
                }
            });
            if let Some(e) = error {
                ui.colored_label(egui::Color32::LIGHT_RED, e);
            }
            dialog::buttons(ui, |ui| {
                if dialog::default_button(ui, verb).clicked() {
                    ok = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if cancel {
            return;
        }
        if !ok {
            self.pages.dialog = Some(d);
            return;
        }
        match d {
            ListDialog::New { name, kind, .. } => match self.lib.check_name(&name, None) {
                Ok(n) => {
                    let id = self.lib.add(&n, kind);
                    self.pages.selected = Some(id);
                    self.save_profiles();
                    // Straight on to filling in what it connects to.
                    self.open_edit(EditTarget::Profile(id), Section::Details);
                }
                Err(e) => self.pages.dialog = Some(ListDialog::New { name, kind, error: Some(e), fresh: false }),
            },
            ListDialog::Rename { id, name, .. } => match self.lib.rename(id, &name) {
                Ok(()) => {
                    let new = self.lib.profile(id).map(|p| p.name.clone()).unwrap_or_default();
                    for s in self.sessions.iter_mut().filter(|s| s.profile == id) {
                        s.name = new.clone();
                    }
                    self.save_profiles();
                }
                Err(e) => self.pages.dialog = Some(ListDialog::Rename { id, name, error: Some(e), fresh: false }),
            },
        }
    }

    /// The pop-up the + button opens: a list of profiles to open a connection from in a new tab. While
    /// one is being opened it shows the progress, and any question the connection asks.
    pub(super) fn picker_window(&mut self, ctx: &egui::Context) {
        let waiting = self.pending.is_some();
        let ids: Vec<u64> = self.lib.profiles.iter().map(|p| p.id).collect();
        let Some(d) = self.picker.as_mut() else { return };
        // Enter opens the chosen profile and Escape cancels; the arrow keys move the choice.
        // While a connection is being opened the progress panel takes Enter and Escape instead.
        let (enter, escape) = if waiting { (false, false) } else { (dialog::enter_pressed(ctx), dialog::escape_pressed(ctx)) };
        if !waiting && !ids.is_empty() {
            let (down, up) = ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowDown), i.consume_key(Modifiers::NONE, Key::ArrowUp)));
            let at = d.selected.and_then(|s| ids.iter().position(|&i| i == s));
            let to = match (at, down, up) {
                (None, true, _) | (None, _, true) => Some(0),
                (Some(i), true, _) => Some((i + 1).min(ids.len() - 1)),
                (Some(i), _, true) => Some(i.saturating_sub(1)),
                _ => None,
            };
            if let Some(i) = to {
                d.selected = Some(ids[i]);
            }
        }
        let mut connect = enter && d.selected.is_some();
        let mut cancel = escape;
        let mut manage = false;
        let mut panel = None;
        dialog::modal(ctx, "new-connection", "New connection", |ui| {
            // The choice is locked while a connection is being opened.
            ui.add_enabled_ui(!waiting, |ui| {
                if self.lib.profiles.is_empty() {
                    ui.label("There are no profiles yet. Choose Manage to add one.");
                } else {
                    egui::ScrollArea::vertical().max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
                        for p in &self.lib.profiles {
                            let summary = p.endpoint.summary(&p.setup);
                            let r = table_row(ui, d.selected == Some(p.id), &[(0.0, p.name.as_str()), (0.45, summary.as_str())], false, true);
                            if r.clicked() {
                                d.selected = Some(p.id);
                                d.error = None;
                            }
                            if r.double_clicked() {
                                d.selected = Some(p.id);
                                connect = true;
                            }
                        }
                    });
                }
            });
            if let Some(e) = &d.error {
                ui.colored_label(egui::Color32::LIGHT_RED, e);
            }
            if let Some(p) = self.pending.as_mut() {
                panel = pending_panel(ui, p);
            } else {
                // On screen: Cancel, Manage, Connect.
                dialog::buttons(ui, |ui| {
                    if ui.add_enabled_ui(d.selected.is_some(), |ui| dialog::default_button(ui, "Connect")).inner.clicked() {
                        connect = true;
                    }
                    if ui.button("Manage\u{2026}").on_hover_text("Add, change or delete profiles").clicked() {
                        manage = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            }
        });
        let selected = d.selected;
        if let Some(a) = panel {
            self.apply_panel(a);
        } else if manage {
            self.picker = None;
            self.pending = None;
            self.pages.page = Page::List;
            self.view = View::Profiles;
        } else if connect {
            if let Some(id) = selected {
                self.pages.selected = Some(id);
                self.connect_profile(ctx, id);
            }
        } else if cancel {
            self.picker = None;
            self.pending = None;
        }
    }
}

/// One row of a list, selectable across its whole width. Each cell is `(where it starts as a
/// fraction of the width, text)` and is clipped to its column. `interactive` false makes a header.
fn table_row(ui: &mut egui::Ui, selected: bool, cells: &[(f32, &str)], strong: bool, interactive: bool) -> egui::Response {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let height = ui.text_style_height(&egui::TextStyle::Body) + 8.0;
    let sense = if interactive { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), sense);
    if ui.is_rect_visible(rect) {
        let v = ui.visuals();
        if selected {
            ui.painter().rect_filled(rect, 2.0, v.selection.bg_fill);
        } else if interactive && response.hovered() {
            ui.painter().rect_filled(rect, 2.0, v.widgets.hovered.weak_bg_fill);
        }
        let color = if selected {
            v.selection.stroke.color
        } else if strong {
            v.strong_text_color()
        } else {
            v.text_color()
        };
        let inner = rect.shrink2(Vec2::new(8.0, 0.0));
        for (i, (start, text)) in cells.iter().enumerate() {
            let left = inner.left() + inner.width() * start;
            let right = cells.get(i + 1).map_or(inner.right(), |(next, _)| inner.left() + inner.width() * next - 8.0);
            let column = egui::Rect::from_min_max(Pos2::new(left, rect.top()), Pos2::new(right, rect.bottom()));
            ui.painter_at(column).text(Pos2::new(left, rect.center().y), egui::Align2::LEFT_CENTER, text, font.clone(), color);
        }
    }
    response
}
