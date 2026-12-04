//! The pages that edit one set of values: the Set-Up pages, the Preferences page and a profile's
//! details. They work on whatever values they are given, so the same page edits a saved profile or
//! the defaults that new profiles start from. Saving and applying changes is the caller's job.

use crate::layout;
use crate::prefs::{Prefs, ResizeMode, DEFAULT_TERMINAL_TYPE, MAX_FONT_HEIGHT, MAX_SCROLLBACK_LINES, MIN_FONT_HEIGHT, TERMINAL_TYPES};
use crate::profiles::Endpoint;
use crate::tabs;
use eframe::egui::{self, Vec2};
use vt520_setup::settings::{Settings, Value};
use vt520_setup::{Catalogue, Kind as SettingKind, Setting};

/// The Set-Up values that describe the serial line itself, as opposed to terminal behaviour that
/// applies to any connection (local echo, answerback, flow control and so on).
pub const SERIAL_LINE_SETTINGS: [&str; 4] = ["transmit_speed", "comm_word_size", "comm_parity", "comm_stop_bits"];

/// Catalogue entries the Set-Up page leaves out: saving is automatic, and the page has its own way out.
fn hidden_setting(id: &str) -> bool {
    matches!(id, "save_settings" | "exit_setup")
}

/// The Set-Up menu that only applies to serial profiles.
fn serial_only_menu(menu: &str) -> bool {
    menu == "modem"
}

/// Settings of the serial line itself (the port select dialog and receive speed included).
fn serial_only_setting(id: &str) -> bool {
    id == "comm_port_select" || id == "receive_speed" || SERIAL_LINE_SETTINGS.contains(&id)
}

/// Draw the control for one Set-Up value. Returns true if it changed. Actions, dialogs and groups
/// hold no value and are not drawn here.
pub fn setting_row(ui: &mut egui::Ui, cat: &Catalogue, settings: &mut Settings, s: &Setting) -> bool {
    let mut changed = false;
    match s.kind {
        SettingKind::Bool => {
            let mut v = settings.get_bool(&s.id).unwrap_or(false);
            if ui.checkbox(&mut v, &s.label).changed() && settings.set(cat, &s.id, v).is_ok() {
                changed = true;
            }
        }
        SettingKind::Enum => {
            // The Terminal ID to host depends on the emulation mode: VT100 and VT52 mode offer only the VT100 family,
            // and show the one in effect if an earlier choice does not fit.
            let narrowed = s.id == "terminal_id_to_host";
            let is_mode = s.id == "emulation_mode";
            let cur = if narrowed { settings.effective_terminal_id().to_string() } else { settings.get_text(&s.id).unwrap_or("").to_string() };
            let allowed = Settings::terminal_ids_for_mode(settings.get_text("emulation_mode").unwrap_or("VT520"));
            ui.horizontal(|ui| {
                ui.label(&s.label);
                egui::ComboBox::from_id_salt(&s.id).selected_text(cur.clone()).show_ui(ui, |ui| {
                    for c in s.choices.iter().filter(|c| !narrowed || allowed.contains(&c.as_str())) {
                        if !ui.selectable_label(&cur == c, c).clicked() {
                            continue;
                        }
                        // A mode brings its own Terminal ID to host with it.
                        let done = if is_mode { settings.set_emulation_mode(cat, c) } else { settings.set(cat, &s.id, c.as_str()) };
                        changed |= done.is_ok();
                    }
                });
            });
            if narrowed && allowed.len() < s.choices.len() {
                ui.small(if allowed.len() == 1 {
                    "VT52 mode identifies itself as a VT52."
                } else {
                    "VT100 mode announces a VT100-family ID only."
                });
            }
        }
        SettingKind::Text => {
            let mut v = settings.get_text(&s.id).unwrap_or("").to_string();
            ui.horizontal(|ui| {
                ui.label(&s.label);
                if ui.text_edit_singleline(&mut v).changed() && settings.set(cat, &s.id, Value::Text(v)).is_ok() {
                    changed = true;
                }
            });
        }
        SettingKind::Action | SettingKind::Dialog | SettingKind::Group => {}
    }
    changed
}

#[derive(Default)]
pub struct SetupOutcome {
    pub changed: bool,
    /// The id of an action button that was pressed ("clear_display" and so on).
    pub action: Option<String>,
}

/// The Set-Up pages: a tab per menu and the values on the chosen one. `serial` says whether the
/// serial line settings and the Modem menu apply (the profile is a serial port, or these are the
/// defaults). `live` says whether a connection from the profile is open in the active tab, which the buttons that
/// act on the screen need.
pub fn setup_page(ui: &mut egui::Ui, cat: &Catalogue, settings: &mut Settings, menu: &mut String, serial: bool, live: bool) -> SetupOutcome {
    let mut out = SetupOutcome::default();
    let mut menus: Vec<String> = Vec::new();
    for s in cat.in_scope() {
        if !menus.contains(&s.menu) {
            menus.push(s.menu.clone());
        }
    }
    if !serial && serial_only_menu(menu) || !menus.contains(menu) {
        *menu = "main".into();
    }
    let style = tabs::TabStyle::for_window(ui);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        ui.horizontal_wrapped(|ui| {
            for m in &menus {
                let enabled = serial || !serial_only_menu(m);
                let r = tabs::tab(ui, &m.replace('_', " "), *menu == *m, enabled, false, &style);
                if r.clicked {
                    *menu = m.clone();
                }
                if !enabled {
                    if let Some(resp) = r.response {
                        resp.on_hover_text("Serial profiles only");
                    }
                }
            }
        });
    });
    ui.add_space(8.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for s in cat.in_scope().filter(|s| s.menu == *menu && !hidden_setting(&s.id)) {
            let enabled = serial || !serial_only_setting(&s.id);
            ui.add_enabled_ui(enabled, |ui| match s.kind {
                SettingKind::Bool | SettingKind::Enum | SettingKind::Text => {
                    out.changed |= setting_row(ui, cat, settings, s);
                }
                SettingKind::Action => {
                    let acts_on_screen = matches!(s.id.as_str(), "clear_display" | "reset_session");
                    let hover = match s.id.as_str() {
                        "restore_settings" => "Go back to the settings as they were when this page was opened",
                        _ if acts_on_screen && !live => "Open this profile in a tab to use this",
                        _ => "",
                    };
                    if ui.add_enabled(live || !acts_on_screen, egui::Button::new(&s.label)).on_hover_text(hover).on_disabled_hover_text(hover).clicked() {
                        out.action = Some(s.id.clone());
                    }
                }
                SettingKind::Dialog | SettingKind::Group => {
                    ui.label(format!("{} (not editable here yet)", s.label));
                }
            })
            .response
            .on_disabled_hover_text("Serial profiles only");
        }
    });
    out
}

/// What the Preferences page shows about the program rather than about the values being edited.
pub struct PrefsInfo {
    /// A BDF font is installed, so the size is a magnification rather than a pixel height.
    pub has_user_font: bool,
    /// Physical pixels per point: the display scaling the sizes below are multiplied by.
    pub pixels_per_point: f32,
    /// Why the chosen TrueType file cannot be used, if it cannot.
    pub font_error: Option<String>,
    pub trace_path: String,
    pub font_note: String,
}

/// Beside a size set at 100% display scaling: what it comes to on this display, if that differs.
fn scaling_note(ui: &mut egui::Ui, pixels_per_point: f32, unit: &str, size: usize) {
    if (pixels_per_point - 1.0).abs() > 0.01 {
        let actual = layout::physical(size, pixels_per_point);
        ui.weak(format!("= {actual}{unit} at {}% display scaling", (pixels_per_point * 100.0).round()));
    }
}

/// The Preferences page. Returns true if anything changed.
pub fn prefs_page(ui: &mut egui::Ui, prefs: &mut Prefs, info: &PrefsInfo) -> bool {
    let before = prefs.clone();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.strong("When the window is resized");
        ui.radio_value(&mut prefs.resize, ResizeMode::ScaleFont, "Scale the font to fill the window");
        ui.radio_value(&mut prefs.resize, ResizeMode::ChangeSize, "Change the number of rows and columns");
        if prefs.resize == ResizeMode::ChangeSize {
            ui.indent("fixed-font", |ui| {
                if info.has_user_font {
                    ui.horizontal(|ui| {
                        ui.label("Font magnification");
                        ui.add(egui::DragValue::new(&mut prefs.bdf_scale).range(1..=6));
                        scaling_note(ui, info.pixels_per_point, "x", prefs.bdf_scale);
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.label("Font height");
                        ui.add(egui::DragValue::new(&mut prefs.font_height).range(MIN_FONT_HEIGHT..=MAX_FONT_HEIGHT));
                        scaling_note(ui, info.pixels_per_point, " px", prefs.font_height);
                    });
                }
            });
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Screen colour");
            egui::ComboBox::from_id_salt("colors").selected_text(prefs.colors.clone()).show_ui(ui, |ui| {
                for c in ["white", "green", "amber"] {
                    ui.selectable_value(&mut prefs.colors, c.to_string(), c);
                }
            });
        });
        ui.checkbox(&mut prefs.ansi_colors, "Show ANSI colours");
        ui.small(
            "Shows the colours a host asks for: the 16 standard colours, the 256-colour palette and true colour.              The real VT520 is monochrome, so turn it off for the strict look; text then uses only the screen colour.",
        );
        ui.add_enabled(
            prefs.ansi_colors,
            egui::Checkbox::new(&mut prefs.bold_is_bright, "Show bold text in the bright form of its colour"),
        );
        ui.separator();
        ui.strong("Terminal type");
        ui.horizontal(|ui| {
            ui.label("Name given to the host");
            let preset = TERMINAL_TYPES.contains(&prefs.terminal_type.as_str());
            egui::ComboBox::from_id_salt("terminal-type")
                .selected_text(if preset { prefs.terminal_type.as_str() } else { "Other..." })
                .show_ui(ui, |ui| {
                    for t in TERMINAL_TYPES {
                        ui.selectable_value(&mut prefs.terminal_type, t.to_string(), t);
                    }
                    if ui.selectable_label(!preset, "Other...").clicked() && preset {
                        prefs.terminal_type.clear();
                    }
                });
            if !preset {
                ui.add(egui::TextEdit::singleline(&mut prefs.terminal_type).desired_width(150.0).hint_text(DEFAULT_TERMINAL_TYPE));
            }
        });
        ui.small(
            "The name a host looks up in its terminal database (TERM) to learn what this terminal can do, sent when the connection starts. It is separate from the Set-Up's \"Terminal ID to host\", which is what the terminal answers              when the host asks \"what are you?\". A host sends colour only if its database says this name has it, and vt520              does not: choose vt525 for 8 colours. xterm-256color gets 256 colours and true colour from most programs, but              also promises xterm features this terminal lacks (such as the alternate screen), so vt525 is the safer choice.              Applies from the next connection; Telnet is also told straight away, though many hosts read it only at login.",
        );
        ui.separator();
        ui.strong("Scroll-back");
        ui.horizontal(|ui| {
            ui.label("Lines kept");
            ui.add(egui::DragValue::new(&mut prefs.scrollback_lines).range(0..=MAX_SCROLLBACK_LINES).speed(50));
        });
        ui.small(
            "Use the mouse wheel or the scroll bar to look back at earlier output, or Shift+Page Up and Shift+Page Down. \
             Typing returns to the end. Select text to copy it, as on the screen. 0 turns scroll-back off.",
        );
        ui.separator();
        ui.strong("Font");
        ui.horizontal(|ui| {
            ui.label("TrueType file");
            ui.add(egui::TextEdit::singleline(&mut prefs.font_file).desired_width(260.0).hint_text("empty: built-in font"));
        });
        ui.small("A monospace font, e.g. a Nerd Font for Oh My Posh prompts. Windows keeps yours in %LOCALAPPDATA%/Microsoft/Windows/Fonts.");
        if let Some(e) = &info.font_error {
            ui.colored_label(egui::Color32::LIGHT_RED, e);
        }
        ui.separator();
        ui.strong("Text encoding");
        ui.checkbox(&mut prefs.utf8, "Decode host text as UTF-8");
        ui.small(
            "Bytes that are not valid UTF-8 are still shown as VT520 8-bit text, so older hosts keep working. \
             Turn it off for a host that uses accented characters and where you type them: with it on, \
             typed accents are sent as UTF-8.",
        );
        ui.separator();
        ui.strong("When the connection ends");
        ui.checkbox(&mut prefs.close_on_disconnect, "Close a tab when the host closes its connection");
        ui.small("Otherwise the tab stays open showing the end of the session; press Enter in it to reconnect or Escape to close it. Applies to shells and serial ports ending too.");
        ui.checkbox(&mut prefs.ssh_prompts_in_terminal, "Ask for SSH passwords and host keys in the terminal");
        ui.small("Like PuTTY: the tab opens at once and the prompts appear in it. Otherwise a dialog asks. Escape or Ctrl+C cancels a prompt.");
        ui.separator();
        ui.checkbox(&mut prefs.offer_to_save_password, "Offer to save an SSH password after I type one at a prompt");
        ui.small("The offer has a \"Don't ask me again\" box, which turns this off for the profile. Saved passwords are kept in the system credential store.");
        ui.separator();
        ui.checkbox(&mut prefs.trace, "Log host traffic (from the next time it is opened)");
        ui.small(format!("Written to {}", info.trace_path));
        ui.separator();
        ui.small(format!("VT520 version {}", crate::VERSION));
        ui.small(&info.font_note);
    });
    *prefs != before
}

/// What changed on a profile's details page.
#[derive(Default)]
pub struct DetailsOutcome {
    pub endpoint: bool,
    /// The user asked for the list of WSL distributions to be read again.
    pub refresh_wsl: bool,
    pub setup: bool,
    /// The user pressed Save or Clear next to the password.
    pub password: Option<PasswordAction>,
}

pub enum PasswordAction {
    /// Remember this password.
    Save(String),
    Clear,
}

/// The state of the "remember password" row of an SSH profile.
pub struct PasswordPanel<'a> {
    /// A password is remembered in the system credential store.
    pub saved: bool,
    /// What is being typed (kept by the caller so it survives between frames).
    pub input: &'a mut String,
    /// Why the last Save or Clear did not work.
    pub error: Option<&'a str>,
}

/// A profile's details: what it connects to, and for a serial port the line settings, which are
/// the same values as the Set-Up Communications page.
pub fn details_page(
    ui: &mut egui::Ui,
    cat: &Catalogue,
    endpoint: &mut Endpoint,
    setup: &mut Settings,
    password: Option<PasswordPanel<'_>>,
    wsl: &crate::wsl::WslState,
) -> DetailsOutcome {
    let mut out = DetailsOutcome::default();
    let mut refresh_wsl = false;
    let before = endpoint.clone();
    ui.strong(format!("{} profile", endpoint.kind().label()));
    ui.add_space(4.0);
    egui::Grid::new("details").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| match endpoint {
        Endpoint::Local { command, args, directory } => {
            ui.label("Program");
            ui.add(egui::TextEdit::singleline(command).desired_width(280.0).hint_text("empty: your default shell"))
                .on_hover_text("A full path can have spaces in it; no quotes are needed");
            ui.end_row();
            ui.label("Arguments");
            ui.add(egui::TextEdit::singleline(args).desired_width(280.0).hint_text("for example: -NoLogo -NoProfile"))
                .on_hover_text("Command line arguments for the program. Quotes keep spaces inside one argument.\n\nFor the shell's own plain prompt, without Oh My Posh and the like: PowerShell -NoProfile, cmd.exe /D");
            ui.end_row();
            ui.label("Start in");
            ui.add(egui::TextEdit::singleline(directory).desired_width(280.0).hint_text("empty: where this app was started"))
                .on_hover_text("The folder the program starts in, the same for cmd.exe and PowerShell. ~ is your home folder.");
            ui.end_row();
        }
        Endpoint::Wsl { distribution, user, directory } => {
            use crate::wsl::WslState;
            let installed: &[String] = if let WslState::Ready(names) = wsl { names } else { &[] };
            // The default distribution is the first one listed. It is marked as such and is what is
            // chosen when the profile names none; choosing it leaves the name empty, so the profile keeps
            // following whichever distribution WSL has as its default.
            let default_name = installed.first();
            let is_default = |d: &str| d.is_empty() || default_name.is_some_and(|n| n == d);
            ui.label("Distribution");
            ui.horizontal(|ui| {
                let shown = match default_name {
                    Some(name) if is_default(distribution) => format!("{name} (default)"),
                    None if distribution.is_empty() => "(default distribution)".to_string(),
                    _ => distribution.clone(),
                };
                egui::ComboBox::from_id_salt("wsl-distribution").selected_text(shown).width(240.0).show_ui(ui, |ui| {
                    match default_name {
                        Some(name) => {
                            if ui.selectable_label(is_default(distribution), format!("{name} (default)")).clicked() {
                                distribution.clear();
                            }
                        }
                        // Nothing is known about what is installed.
                        None => {
                            ui.selectable_value(distribution, String::new(), "(default distribution)");
                        }
                    }
                    for name in installed.iter().skip(1) {
                        ui.selectable_value(distribution, name.clone(), name);
                    }
                });
                if ui.button("Refresh").on_hover_text("Read the list of distributions from WSL again").clicked() {
                    refresh_wsl = true;
                }
            });
            ui.end_row();
            match wsl {
                WslState::Checking => {
                    ui.label("");
                    ui.small("Asking WSL which distributions are installed\u{2026}");
                    ui.end_row();
                }
                WslState::Unavailable(why) => {
                    ui.label("");
                    ui.colored_label(egui::Color32::LIGHT_RED, why);
                    ui.end_row();
                }
                WslState::Ready(names) if !distribution.is_empty() && !names.iter().any(|n| n == distribution) => {
                    ui.label("");
                    ui.small("This name is not in the list WSL gave; it is used as typed in the profile.");
                    ui.end_row();
                }
                WslState::Ready(_) => {}
            }
            ui.label("User");
            ui.add(egui::TextEdit::singleline(user).desired_width(280.0).hint_text("empty: the distribution's default user"))
                .on_hover_text("Passed to wsl.exe as --user");
            ui.end_row();
            ui.label("Start in");
            ui.add(egui::TextEdit::singleline(directory).desired_width(280.0).hint_text("empty: the Linux home folder (~)"))
                .on_hover_text("Passed to wsl.exe as --cd. ~ is the Linux home folder, a path starting with / is a Linux path, anything else must be a Windows path.");
            ui.end_row();
        }
        Endpoint::Ssh { user, host, port } => {
            ui.label("User");
            ui.add(egui::TextEdit::singleline(user).desired_width(280.0).hint_text("empty: your local user name"));
            ui.end_row();
            host_and_port(ui, host, port, "22");
        }
        Endpoint::Telnet { host, port } => host_and_port(ui, host, port, "23"),
        Endpoint::Serial { port } => {
            ui.label("Port");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(port).desired_width(120.0).hint_text("COM1"));
                egui::ComboBox::from_id_salt("serial-ports").selected_text("Detected ports").show_ui(ui, |ui| {
                    let ports = serialport::available_ports().unwrap_or_default();
                    if ports.is_empty() {
                        ui.label("No serial ports found");
                    }
                    for p in ports {
                        if ui.selectable_label(*port == p.port_name, &p.port_name).clicked() {
                            *port = p.port_name;
                        }
                    }
                });
            });
            ui.end_row();
        }
    });
    out.endpoint = *endpoint != before;
    out.refresh_wsl = refresh_wsl;
    if let (Endpoint::Ssh { .. }, Some(panel)) = (&*endpoint, password) {
        ui.add_space(8.0);
        out.password = password_row(ui, panel);
    }
    if matches!(endpoint, Endpoint::Serial { .. }) {
        ui.add_space(8.0);
        ui.strong("Line settings");
        for id in SERIAL_LINE_SETTINGS {
            if let Some(s) = cat.get(id) {
                out.setup |= setting_row(ui, cat, setup, s);
            }
        }
        ui.small("These are the Communications values in Set-Up. The port uses the transmit speed.");
    }
    if let Err(e) = endpoint.target(setup) {
        ui.add_space(8.0);
        ui.colored_label(egui::Color32::LIGHT_YELLOW, format!("To connect: {e}"));
    }
    out
}

/// Remember or forget the password for an SSH profile.
fn password_row(ui: &mut egui::Ui, panel: PasswordPanel<'_>) -> Option<PasswordAction> {
    let mut action = None;
    ui.strong("Password");
    ui.horizontal(|ui| {
        let hint = if panel.saved { "saved: type to replace it" } else { "none saved" };
        ui.add(egui::TextEdit::singleline(panel.input).password(true).desired_width(200.0).hint_text(hint));
        if ui.add_enabled(!panel.input.is_empty(), egui::Button::new("Save")).clicked() {
            action = Some(PasswordAction::Save(std::mem::take(panel.input)));
        }
        if ui.add_enabled(panel.saved, egui::Button::new("Clear")).on_hover_text("Forget the saved password").clicked() {
            action = Some(PasswordAction::Clear);
        }
    });
    if let Some(e) = panel.error {
        ui.colored_label(egui::Color32::LIGHT_RED, e);
    }
    ui.small(format!(
        "Kept in {}, not in the profile file, and only sent to this user, host and port. \
         Keys and the ssh-agent are tried first, so it is only used if the host does not accept them.",
        crate::secrets::store_name()
    ));
    action
}

/// The host and port rows shared by SSH and Telnet.
fn host_and_port(ui: &mut egui::Ui, host: &mut String, port: &mut String, default_port: &str) {
    ui.label("Host");
    ui.add(egui::TextEdit::singleline(host).desired_width(280.0));
    ui.end_row();
    ui.label("Port");
    ui.add(egui::TextEdit::singleline(port).desired_width(80.0).hint_text(default_port));
    ui.end_row();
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
