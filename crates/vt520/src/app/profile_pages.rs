//! The Profiles page (the list of saved profiles and the editor for one of them, or for the
//! defaults new ones start from) and the pop-up that opens a connection from a profile in a new tab.

use super::*;
use crate::profiles::Endpoint;
use crate::secrets::{self, OsStore};
use crate::settings_ui::{self, PasswordAction, PasswordPanel, PrefsInfo};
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
    /// What is being typed in the password box of the SSH profile being edited.
    password_input: String,
    /// Why the last attempt to save or clear a password failed.
    password_error: Option<String>,
    /// The profile whose remembered password was last confirmed to still be in the credential store
    /// (a profiles file copied from another computer says "saved" without the password).
    password_checked: Option<u64>,
}

impl PageState {
    /// Back to the list, forgetting what an edit page was holding on to.
    pub fn show_list(&mut self) {
        self.page = Page::List;
        self.snapshot = None;
    }

    /// The list page, with `selected` picked to begin with.
    pub fn new(selected: Option<u64>) -> Self {
        PageState { selected, ..PageState::default() }
    }
}

impl Default for PageState {
    fn default() -> Self {
        PageState { page: Page::List, selected: None, dialog: None, setup_menu: "main".into(), snapshot: None, font_check: (String::new(), None), password_input: String::new(), password_error: None, password_checked: None }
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

/// A question to the user: remember the password just typed to log in to this profile?
pub struct PasswordOffer {
    pub profile: u64,
    pub password: String,
    /// A password is already saved, and was not accepted.
    pub replacing: bool,
    /// The "Don't ask me again" box.
    pub dont_ask: bool,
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

    /// Once WSL turns out to be there with a distribution in it, add a profile for it that uses the
    /// defaults. This is done once only, so a profile that is deleted stays deleted.
    pub(super) fn add_default_wsl_profile(&mut self) {
        let crate::wsl::WslState::Ready(names) = self.wsl.state() else { return };
        if self.state.wsl_profile_done || names.is_empty() {
            return;
        }
        let names = names.clone();
        if self.lib.add_default_wsl_profile(&names).is_some() {
            self.save_profiles();
        }
        self.state.wsl_profile_done = true;
        let _ = self.state.save(&self.state_path);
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

    /// A new terminal type reaches the host when the user is back at the terminal, not on every keystroke in the
    /// Preferences field. Telnet can send it again; for SSH and local shells it applies from the next connection.
    pub(super) fn announce_terminal_types(&mut self) {
        let mut notice = None;
        for s in &mut self.sessions {
            let name = s.prefs.term_type().to_string();
            let Some(conn) = s.conn.as_mut() else { continue };
            if let Some(sent) = conn.terminal_type_changed(&name) {
                notice = Some(if sent {
                    format!("Terminal type {name} sent to the host. Many hosts read it only at login: reconnect if it has no effect.")
                } else {
                    format!("Terminal type {name} applies from the next connection: reconnect, or open a new tab.")
                });
            }
        }
        if notice.is_some() {
            self.notice = notice;
        }
    }

    fn apply_prefs(&mut self, target: EditTarget) {
        if let EditTarget::Profile(id) = target {
            let Some(prefs) = self.lib.profile(id).map(|p| p.prefs.clone()) else { return };
            for s in self.sessions.iter_mut().filter(|s| s.profile == id) {
                s.term.set_utf8(prefs.utf8);
                s.term.set_reports_colour(prefs.ansi_colors);
                s.term.set_scrollback_limit(prefs.scrollback_lines);
                s.prefs = prefs.clone();
            }
        }
    }

    /// Look at the tabs that have just logged in: if the user typed a password to do it, offer to
    /// remember it (unless the profile says not to ask).
    pub(super) fn collect_password_offers(&mut self) {
        for i in 0..self.sessions.len() {
            if !self.sessions[i].connected() {
                continue;
            }
            let Some(slot) = self.sessions[i].typed.take() else { continue };
            let Some(password) = slot.lock().ok().and_then(|mut typed| typed.take()) else { continue };
            let profile = self.sessions[i].profile;
            if let Some(replacing) = self.lib.profile(profile).and_then(|p| p.offer_to_save()) {
                self.offers.push(PasswordOffer { profile, password, replacing, dont_ask: false });
            }
        }
    }

    /// A login that went through a pop-up has finished. If the "Save password" box was ticked,
    /// remember the password that was typed. (When that box was there and left empty, nothing more
    /// is asked: the box was the offer.)
    pub(super) fn remember_typed_password(&mut self, profile: u64, typed: &TypedPassword, save: bool) {
        let typed = typed.lock().ok().and_then(|mut t| t.take());
        let (true, Some(password)) = (save, typed) else { return };
        let Some(p) = self.lib.profile_mut(profile) else { return };
        match secrets::save_password(&OsStore, profile, &p.endpoint, &password) {
            Ok(()) => {
                p.password_saved = true;
                self.save_profiles();
            }
            Err(e) => self.notice = Some(format!("could not save the password: {e}")),
        }
    }

    /// The question "Save password?", with a "Don't ask me again" box that turns the offer off in the
    /// profile's Preferences. (Used when the password was typed in the terminal, which has no room
    /// for a box; a password typed in a pop-up gets the box there instead.)
    pub(super) fn offer_window(&mut self, ctx: &egui::Context) {
        let Some(name) = self.offers.first().map(|o| self.lib.profile(o.profile).map(|p| p.name.clone())) else { return };
        let Some(name) = name else {
            // The profile was deleted while the question was waiting.
            self.offers.remove(0);
            return;
        };
        let mut answer = None;
        // Enter is Yes, the default; Escape is No.
        if dialog::enter_pressed(ctx) {
            answer = Some(true);
        } else if dialog::escape_pressed(ctx) {
            answer = Some(false);
        }
        let offer = &mut self.offers[0];
        dialog::modal(ctx, "save-password", "Save password?", |ui| {
            if offer.replacing {
                ui.label(format!("The saved password for \"{name}\" was not accepted. Save the one you just typed instead?"));
            } else {
                ui.label(format!("Save the password for \"{name}\", so you are not asked for it next time?"));
            }
            ui.small(format!("It is kept in {}, not in the profile file.", secrets::store_name()));
            ui.add_space(4.0);
            ui.checkbox(&mut offer.dont_ask, "Don't ask me again");
            dialog::buttons(ui, |ui| {
                if dialog::default_button(ui, "Yes").clicked() {
                    answer = Some(true);
                }
                if ui.button("No").clicked() {
                    answer = Some(false);
                }
            });
        });
        let Some(yes) = answer else { return };
        let offer = self.offers.remove(0);
        let Some(p) = self.lib.profile_mut(offer.profile) else { return };
        let mut changed = false;
        let mut dont_ask = offer.dont_ask;
        if yes {
            match secrets::save_password(&OsStore, offer.profile, &p.endpoint, &offer.password) {
                Ok(()) => {
                    p.password_saved = true;
                    changed = true;
                }
                Err(e) => {
                    // Asking again every time would only repeat the failure.
                    self.notice = Some(format!("could not save the password: {e}. The offer is off for this profile; turn it on in its Preferences."));
                    dont_ask = true;
                }
            }
        }
        if dont_ask && p.prefs.offer_to_save_password {
            p.prefs.offer_to_save_password = false;
            changed = true;
        }
        if changed {
            self.apply_prefs(EditTarget::Profile(offer.profile));
            self.save_profiles();
        }
    }

    pub(super) fn delete_profile(&mut self, id: u64) {
        if self.lib.profile(id).is_some_and(|p| p.password_saved) {
            if let Err(e) = secrets::clear_password(&OsStore, id) {
                self.notice = Some(format!("could not remove the saved password: {e}"));
            }
        }
        // Whatever takes the deleted profile's place in the list is selected: the one that moves up
        // into its row, or else the one above.
        let at = self.lib.profiles.iter().position(|p| p.id == id);
        self.lib.remove(id);
        if self.pages.selected == Some(id) {
            self.pages.selected = at.and_then(|i| self.lib.profiles.get(i).or_else(|| i.checked_sub(1).and_then(|j| self.lib.profiles.get(j)))).map(|p| p.id);
        }
        // Tabs opened from it stay open, no longer tied to anything.
        for s in self.sessions.iter_mut().filter(|s| s.profile == id) {
            s.profile = 0;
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
        // Up and Down move the selection, unless a pop-up or a text field has the keyboard.
        let mut moved = false;
        let busy = self.pages.dialog.is_some() || self.picker.is_some() || self.pending.is_some() || self.confirm.is_some() || ui.ctx().egui_wants_keyboard_input();
        if !busy && !self.lib.profiles.is_empty() {
            let (down, up) = ui.ctx().input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowDown), i.consume_key(Modifiers::NONE, Key::ArrowUp)));
            let ids: Vec<u64> = self.lib.profiles.iter().map(|p| p.id).collect();
            let at = selected.and_then(|s| ids.iter().position(|&i| i == s));
            let to = match (at, down, up) {
                (None, true, _) | (None, _, true) => Some(0),
                (Some(i), true, _) => Some((i + 1).min(ids.len() - 1)),
                (Some(i), _, true) => Some(i.saturating_sub(1)),
                _ => None,
            };
            if let Some(i) = to {
                moved = selected != Some(ids[i]);
                selected = Some(ids[i]);
            }
        }
        // Enter connects to the selected profile.
        if let (false, Some(id)) = (busy, selected) {
            if dialog::enter_pressed(ui.ctx()) {
                action = Some(ListAction::Connect(id));
            }
        }
        ui.strong("Profiles");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if dialog::default_button(ui, "New\u{2026}").clicked() {
                action = Some(ListAction::New);
            }
            ui.add_enabled_ui(selected.is_some(), |ui| {
                let id = selected.unwrap_or(0);
                if dialog::default_button(ui, "Edit\u{2026}").on_hover_text("Change what this profile connects to, its Set-Up and its Preferences").clicked() {
                    action = Some(ListAction::Edit(id));
                }
                if dialog::default_button(ui, "Rename\u{2026}").clicked() {
                    action = Some(ListAction::Rename(id));
                }
                if dialog::default_button(ui, "Copy").clicked() {
                    action = Some(ListAction::Copy(id));
                }
                if dialog::default_button(ui, "Delete").clicked() {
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
            } else {
                const COLUMNS: [f32; 3] = [0.0, 0.34, 0.5];
                let users = crate::ssh::DefaultUser::load(&ssh_dir());
                table_row(ui, false, &[(COLUMNS[0], "Name"), (COLUMNS[1], "Type"), (COLUMNS[2], "Connects to")], true, false);
                for p in &self.lib.profiles {
                    let summary = p.endpoint.summary(&p.setup, &|host| users.for_host(host));
                    let cells = [(COLUMNS[0], p.name.as_str()), (COLUMNS[1], p.endpoint.kind().label()), (COLUMNS[2], summary.as_str())];
                    let r = table_row(ui, selected == Some(p.id), &cells, false, true);
                    // Keep the row the arrow keys moved to in view.
                    if moved && selected == Some(p.id) {
                        r.scroll_to_me(None);
                    }
                    if r.clicked() || r.secondary_clicked() {
                        selected = Some(p.id);
                    }
                    if r.double_clicked() {
                        action = Some(ListAction::Connect(p.id));
                    }
                    // Right-click: everything the buttons above do, for this profile.
                    r.context_menu(|ui| {
                        let id = p.id;
                        menu_item(ui, "Connect", &mut action, ListAction::Connect(id));
                        ui.separator();
                        menu_item(ui, "Edit\u{2026}", &mut action, ListAction::Edit(id));
                        menu_item(ui, "Rename\u{2026}", &mut action, ListAction::Rename(id));
                        menu_item(ui, "Copy", &mut action, ListAction::Copy(id));
                        menu_item(ui, "Delete", &mut action, ListAction::Delete(id));
                        ui.separator();
                        menu_item(ui, "New profile\u{2026}", &mut action, ListAction::New);
                        ui.separator();
                        menu_item(ui, "Default Set-Up\u{2026}", &mut action, ListAction::Defaults(Section::SetUp));
                        menu_item(ui, "Default Preferences\u{2026}", &mut action, ListAction::Defaults(Section::Prefs));
                    });
                }
            }
            // Right-click below the rows: what does not need a profile.
            let rest = (ui.clip_rect().bottom() - ui.cursor().top()).max(24.0);
            let blank = ui.allocate_response(Vec2::new(ui.available_width(), rest), Sense::click());
            blank.context_menu(|ui| {
                menu_item(ui, "New profile\u{2026}", &mut action, ListAction::New);
                ui.separator();
                menu_item(ui, "Default Set-Up\u{2026}", &mut action, ListAction::Defaults(Section::SetUp));
                menu_item(ui, "Default Preferences\u{2026}", &mut action, ListAction::Defaults(Section::Prefs));
            });
        });
        ui.separator();
        // Centred in a band of its own, against the right edge. The row runs right to left, so the
        // last button comes first.
        ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 36.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if dialog::default_button(ui, "Preferences\u{2026}").clicked() {
                action = Some(ListAction::Defaults(Section::Prefs));
            }
            if dialog::default_button(ui, "Set-Up\u{2026}").clicked() {
                action = Some(ListAction::Defaults(Section::SetUp));
            }
            ui.label("Defaults for new profiles:");
        });
        // An option for the whole app, not for a profile.
        let mut single = self.state.single_instance;
        ui.horizontal(|ui| {
            ui.checkbox(&mut single, "Launch all connections in a single window").on_hover_text(
                "When on, starting VT520 again (such as from the taskbar's Jump List) connects in a new tab of the window already open, instead of opening another window. Takes effect the next time VT520 starts.",
            );
        });
        if single != self.state.single_instance {
            self.state.single_instance = single;
            self.save_state();
        }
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
                    if self.lib.profile(new).is_some_and(|p| p.password_saved) {
                        if let Err(e) = secrets::copy_password(&OsStore, id, new) {
                            // The copy asks for the password instead.
                            self.notice = Some(format!("could not copy the saved password: {e}"));
                            if let Some(p) = self.lib.profile_mut(new) {
                                p.password_saved = false;
                            }
                        }
                    }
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
            // The way out of the page (changes are already applied), so it is drawn as the main button.
            if dialog::default_button(ui, "\u{2190} Profiles").clicked() {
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
            let App { cat, lib, pages, factory, sessions, active, user_font, wsl, .. } = self;
            // Which tab, if any, is open from this profile: the buttons that act on the screen need it.
            let live = matches!(target, EditTarget::Profile(id) if sessions.get(*active).is_some_and(|s| s.profile == id));
            match (section, target) {
                (Section::Details, EditTarget::Profile(id)) => {
                    if let Some(p) = lib.profile_mut(id) {
                        // Another computer's profiles file can say a password is saved when it is not.
                        if pages.password_checked != Some(id) {
                            pages.password_checked = Some(id);
                            pages.password_input.clear();
                            pages.password_error = None;
                            if p.password_saved && !secrets::has_password(&OsStore, id) {
                                p.password_saved = false;
                                endpoint_changed = true;
                            }
                        }
                        let panel = PasswordPanel { saved: p.password_saved, input: &mut pages.password_input, error: pages.password_error.as_deref() };
                        let out = settings_ui::details_page(ui, cat, &mut p.endpoint, &mut p.setup, Some(panel), wsl.state());
                        if out.refresh_wsl {
                            wsl.refresh();
                        }
                        endpoint_changed |= out.endpoint;
                        setup_changed = out.setup;
                        match out.password {
                            Some(PasswordAction::Save(pw)) => match secrets::save_password(&OsStore, id, &p.endpoint, &pw) {
                                Ok(()) => {
                                    p.password_saved = true;
                                    pages.password_error = None;
                                    endpoint_changed = true;
                                }
                                Err(e) => pages.password_error = Some(format!("The password was not saved: {e}")),
                            },
                            Some(PasswordAction::Clear) => match secrets::clear_password(&OsStore, id) {
                                Ok(()) => {
                                    p.password_saved = false;
                                    pages.password_error = None;
                                    endpoint_changed = true;
                                }
                                Err(e) => pages.password_error = Some(format!("The password was not removed: {e}")),
                            },
                            None => {}
                        }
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
                        pixels_per_point: ui.ctx().pixels_per_point(),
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
        // WSL is offered, but greyed out, where it cannot be used.
        let wsl_why_not = self.wsl.why_not();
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
                            match (k, &wsl_why_not) {
                                (Kind::Wsl, Some(why)) => {
                                    ui.add_enabled(false, egui::Button::selectable(false, k.label())).on_disabled_hover_text(why);
                                }
                                _ => {
                                    ui.selectable_value(&mut **kind, k, k.label());
                                }
                            }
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
        let offer = self.pending.as_ref().and_then(|p| self.lib.profile(p.profile)).and_then(|p| p.offer_to_save());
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
                        let users = crate::ssh::DefaultUser::load(&ssh_dir());
                        for p in &self.lib.profiles {
                            let summary = p.endpoint.summary(&p.setup, &|host| users.for_host(host));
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
                panel = pending_panel(ui, p, offer);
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

/// One entry of a right-click menu: choosing it asks for `value` and closes the menu.
fn menu_item(ui: &mut egui::Ui, label: &str, action: &mut Option<ListAction>, value: ListAction) {
    if ui.button(label).clicked() {
        *action = Some(value);
        ui.close();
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
