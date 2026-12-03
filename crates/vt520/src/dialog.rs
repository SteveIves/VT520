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

use eframe::egui::{self, Align, Button, Context, Id, Key, Layout, Modifiers, Response, Ui};

pub const DIALOG_WIDTH: f32 = 340.0;

/// Show a modal pop-up with a title. The window behind it cannot be clicked while it is open.
pub fn modal<R>(ctx: &Context, id: &str, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Modal::new(Id::unique(id))
        .show(ctx, |ui| {
            set_width(ui);
            ui.strong(title);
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

/// The default button, drawn highlighted; Enter presses it (see [`enter_pressed`]).
pub fn default_button(ui: &mut Ui, text: &str) -> Response {
    ui.add(Button::new(text).fill(ui.visuals().selection.bg_fill))
}

/// Fix the width of a dialog's content. Call first in the dialog's body.
pub fn set_width(ui: &mut Ui) {
    ui.set_width(DIALOG_WIDTH);
}

/// A right-justified row of buttons. Add the primary button FIRST: the row runs right to left, so
/// it ends up rightmost, with the buttons added after it to its left (on screen: Cancel, ..., Primary).
pub fn buttons(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
}
