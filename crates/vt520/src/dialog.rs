//! Conventions shared by every pop-up dialog.
//!
//! * The button row is right-justified.
//! * The affirmative (primary) button is the rightmost; Cancel is to its left, and any other
//!   choice (such as "Don't save") sits between them.
//! * The dialog has a definite width, so the right-justified row has an edge to align to.
//! * It is modal: the rest of the window is blocked, and the keyboard goes to the dialog, never to
//!   the terminal behind it (the app checks `modal_open`). Enter presses the default (affirmative)
//!   button, which is drawn highlighted, and Escape presses Cancel (or No).
//!
//! Always open a pop-up with [`modal`].

use eframe::egui::{self, Align, Align2, Button, Color32, Context, Frame, Id, Key, Layout, Margin, Modifiers, Response, RichText, Sense, Ui, UiBuilder, Vec2};

pub const DIALOG_WIDTH: f32 = 340.0;

/// Room added between the frame of a roomy pop-up (see [`modal_of_width`]) and what is in it.
const ROOMY_MARGIN: i8 = 10;

/// Show a modal pop-up with a title. The window behind it cannot be clicked while it is open, and it can be
/// moved by dragging its title.
pub fn modal<R>(ctx: &Context, id: &str, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    show(Id::unique(id), ctx, title, DIALOG_WIDTH, 0, add)
}

/// [`modal`] for a pop-up with a lot in it, such as Set-Up and Preferences, which needs more than the usual width
/// and some room around what is in it (so the body is [`ROOMY_MARGIN`] taller and wider than `width` says).
pub fn modal_of_width<R>(ctx: &Context, id: &str, title: &str, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    show(Id::unique(id), ctx, title, width, ROOMY_MARGIN, add)
}

/// How far the pop-up has been dragged from the middle of the window.
fn dragged_by(ctx: &Context, id: Id) -> Vec2 {
    ctx.data(|d| d.get_temp::<Vec2>(id)).unwrap_or(Vec2::ZERO)
}

fn show<R>(id: Id, ctx: &Context, title: &str, width: f32, extra_margin: i8, add: impl FnOnce(&mut Ui) -> R) -> R {
    let offset = dragged_by(ctx, id);
    let mut frame = Frame::popup(&ctx.global_style());
    frame.inner_margin = Margin::same(frame.inner_margin.left.saturating_add(extra_margin));
    let area = egui::Modal::default_area(id).anchor(Align2::CENTER_CENTER, offset);
    egui::Modal::new(id)
        .area(area)
        .frame(frame)
        .show(ctx, |ui| {
            set_width(ui, width);
            // The title is the handle: drag it to move the pop-up. Kept on screen, so it can always be got back.
            let bar = ui.scope_builder(UiBuilder::new().sense(Sense::drag()), |ui| {
                ui.set_width(ui.available_width());
                ui.strong(title);
            });
            if bar.response.dragged() {
                let screen = ctx.content_rect().size();
                let to = offset + bar.response.drag_delta();
                let limit = (screen / 2.0 - Vec2::splat(60.0)).max(Vec2::ZERO);
                ctx.data_mut(|d| d.insert_temp(id, Vec2::new(to.x.clamp(-limit.x, limit.x), to.y.clamp(-limit.y, limit.y))));
            }
            ui.separator();
            add(ui)
        })
        .inner
}

/// Whether Enter was pressed (and take it, so nothing else sees it): the default button.
pub fn enter_pressed(ctx: &Context) -> bool {
    ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
}

/// Whether Escape was pressed (and take it): Cancel, or No.
pub fn escape_pressed(ctx: &Context) -> bool {
    ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
}

/// The blue of the buttons: the same deep blue in light and dark mode (egui's own highlight colour is a pale blue in
/// light mode), with white text on it.
const BLUE: Color32 = Color32::from_rgb(0, 92, 128);

/// A button in that blue.
fn blue(text: &str) -> Button<'_> {
    Button::new(RichText::new(text).color(Color32::WHITE)).fill(BLUE)
}

/// The default button, drawn highlighted; Enter presses it (see [`enter_pressed`]).
pub fn default_button(ui: &mut Ui, text: &str) -> Response {
    ui.add(blue(text))
}

/// [`default_button`] at least `width` points wide, so a row of them can be all the same width.
pub fn sized_button(ui: &mut Ui, text: &str, width: f32) -> Response {
    ui.add(blue(text).min_size(Vec2::new(width, 0.0)))
}

/// [`default_button`] that can be greyed out: the blue every button on a page, or in the body of a pop-up, is drawn in.
pub fn button_enabled(ui: &mut Ui, enabled: bool, text: &str) -> Response {
    ui.add_enabled(enabled, blue(text))
}

/// Fix the width of a dialog's content, so the right-justified button row has an edge to align to.
fn set_width(ui: &mut Ui, width: f32) {
    ui.set_width(width);
}

/// A right-justified row of buttons. Add the primary button FIRST: the row runs right to left, so
/// it ends up rightmost, with the buttons added after it to its left (on screen: Cancel, ..., Primary).
pub fn buttons(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
}
