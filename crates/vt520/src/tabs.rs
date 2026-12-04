//! Tabs that look like tabs: rounded top corners, flat bottom, the selected one open at the bottom
//! and the same colour as the content under it, the others sitting a little lower and darker.

use eframe::egui::{self, Color32, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

pub struct TabStyle {
    /// Fill of the selected tab: the colour of the content below it.
    pub selected: Color32,
    pub unselected: Color32,
    pub hovered: Color32,
    pub border: Color32,
    pub text: Color32,
    pub selected_text: Color32,
    pub disabled_text: Color32,
}

impl TabStyle {
    /// For a tab strip above a dark terminal screen of colour `content`.
    pub fn over(ui: &Ui, content: Color32) -> TabStyle {
        let v = ui.visuals();
        TabStyle {
            selected: content,
            unselected: v.widgets.inactive.weak_bg_fill,
            hovered: v.widgets.hovered.weak_bg_fill,
            border: v.widgets.noninteractive.bg_stroke.color,
            text: v.text_color(),
            selected_text: v.strong_text_color(),
            disabled_text: v.weak_text_color(),
        }
    }

    /// For a tab strip at the top of an ordinary window body.
    pub fn for_window(ui: &Ui) -> TabStyle {
        let v = ui.visuals();
        TabStyle { selected: v.window_fill, unselected: v.extreme_bg_color, hovered: v.widgets.hovered.weak_bg_fill, ..TabStyle::over(ui, v.window_fill) }
    }
}

#[derive(Default)]
pub struct TabResult {
    pub clicked: bool,
    pub closed: bool,
    pub response: Option<egui::Response>,
}

const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 5.0;
const DROP: f32 = 3.0;
const CLOSE_W: f32 = 18.0;

/// Draw one tab. `enabled` false greys it out and ignores clicks. With `closable`, an × inside the
/// tab reports `closed`.
pub fn tab(ui: &mut Ui, label: &str, selected: bool, enabled: bool, closable: bool, style: &TabStyle) -> TabResult {
    let font = FontId::proportional(14.0);
    let color = if !enabled {
        style.disabled_text
    } else if selected {
        style.selected_text
    } else {
        style.text
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), color);
    let close_w = if closable { CLOSE_W } else { 0.0 };
    let size = Vec2::new(galley.size().x + 2.0 * PAD_X + close_w, galley.size().y + 2.0 * PAD_Y + DROP);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let id = ui.scope_id().with(("tab", label));
    let body = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });

    // Unselected tabs sit a little lower than the selected one.
    let top = if selected { rect.top() } else { rect.top() + DROP };
    let shape = Rect::from_min_max(egui::pos2(rect.left(), top), rect.right_bottom());
    let fill = if selected {
        style.selected
    } else if body.hovered() && enabled {
        style.hovered
    } else {
        style.unselected
    };
    let round = CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 };
    let painter = ui.painter();
    painter.rect_filled(shape, round, fill);
    painter.rect_stroke(shape, round, Stroke::new(1.0, style.border), StrokeKind::Inside);
    if selected {
        // Open the bottom edge so the tab flows into the content below it.
        painter.rect_filled(Rect::from_min_max(egui::pos2(shape.left() + 1.0, shape.bottom() - 1.5), egui::pos2(shape.right() - 1.0, shape.bottom() + 0.5)), 0.0, fill);
    }
    let text_pos = egui::pos2(rect.left() + PAD_X, top + (shape.height() - galley.size().y) / 2.0);
    painter.galley(text_pos, galley, color);

    let mut out = TabResult { clicked: enabled && body.clicked(), closed: false, response: None };
    if closable {
        let x_rect = Rect::from_center_size(egui::pos2(rect.right() - PAD_X + 2.0, top + shape.height() / 2.0), Vec2::splat(CLOSE_W - 2.0));
        let x = ui.interact(x_rect, id.with("close"), if enabled { Sense::click() } else { Sense::hover() });
        if x.hovered() {
            ui.painter().rect_filled(x_rect, 3.0, style.border);
        }
        ui.painter().text(x_rect.center(), egui::Align2::CENTER_CENTER, "\u{d7}", font, color);
        out.closed = enabled && x.on_hover_text("Close").clicked();
        out.clicked &= !out.closed;
    }
    out.response = Some(body);
    out
}

/// The light/dark switch: a small sun while the UI is dark (click for light) and a moon while it is
/// light (click for dark), drawn with shapes so it does not depend on the font having the symbols.
pub fn theme_button(ui: &mut Ui, light: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::CLICK);
    let response = response.on_hover_text(if light { "Switch to dark mode" } else { "Switch to light mode" });
    let v = ui.style().interact(&response);
    if response.hovered() {
        ui.painter().rect_filled(rect, 4.0, v.weak_bg_fill);
    }
    let (c, color) = (rect.center(), if ui.is_enabled() { v.fg_stroke.color } else { ui.visuals().weak_text_color() });
    let painter = ui.painter();
    if light {
        // A crescent: a disc with a bite taken out of it by one in the colour of the background.
        painter.circle_filled(c, 6.5, color);
        painter.circle_filled(c + Vec2::new(3.5, -2.5), 5.5, if response.hovered() { v.weak_bg_fill } else { ui.visuals().panel_fill });
    } else {
        painter.circle_filled(c, 4.0, color);
        for i in 0..8 {
            let a = i as f32 * std::f32::consts::FRAC_PI_4;
            let dir = Vec2::new(a.cos(), a.sin());
            painter.line_segment([c + dir * 6.0, c + dir * 9.0], Stroke::new(1.5, color));
        }
    }
    response
}

/// The program options button: a cog, drawn with shapes like the light/dark switch. It looks pressed while the options
/// pop-up is open.
pub fn options_button(ui: &mut Ui, showing: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::CLICK);
    let response = response.on_hover_text("Program options\n\nSettings for VT520 itself, not for any one profile or connection.");
    let v = ui.style().interact(&response);
    if response.hovered() || showing {
        ui.painter().rect_filled(rect, 4.0, v.weak_bg_fill);
    }
    let (c, color) = (rect.center(), if ui.is_enabled() { v.fg_stroke.color } else { ui.visuals().weak_text_color() });
    let painter = ui.painter();
    // The teeth, then the rim and the hole.
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::FRAC_PI_4;
        let dir = Vec2::new(a.cos(), a.sin());
        painter.line_segment([c + dir * 6.0, c + dir * 9.0], Stroke::new(3.0, color));
    }
    painter.circle_stroke(c, 6.0, Stroke::new(2.0, color));
    painter.circle_stroke(c, 2.0, Stroke::new(1.5, color));
    response
}

/// A zoom button: a plus (`larger`) or a minus, drawn with shapes like the light/dark switch. They make the
/// text and controls of the whole window bigger or smaller, as Ctrl and + or - do.
pub fn zoom_button(ui: &mut Ui, larger: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::CLICK);
    let response = response.on_hover_text(if larger {
        "Make everything larger\n\nEnlarges the text and controls of the whole window, one step each time. The same as pressing Ctrl and +. Ctrl and 0 go back to 100%."
    } else {
        "Make everything smaller\n\nShrinks the text and controls of the whole window, one step each time. The same as pressing Ctrl and -. Ctrl and 0 go back to 100%."
    });
    let v = ui.style().interact(&response);
    if response.hovered() {
        ui.painter().rect_filled(rect, 4.0, v.weak_bg_fill);
    }
    let (c, color) = (rect.center(), if ui.is_enabled() { v.fg_stroke.color } else { ui.visuals().weak_text_color() });
    let painter = ui.painter();
    let stroke = Stroke::new(2.0, color);
    painter.line_segment([c - Vec2::new(5.5, 0.0), c + Vec2::new(5.5, 0.0)], stroke);
    if larger {
        painter.line_segment([c - Vec2::new(0.0, 5.5), c + Vec2::new(0.0, 5.5)], stroke);
    }
    response
}

/// The About button: an "i" in a circle, drawn with shapes like the light/dark switch. It looks
/// pressed while the About view is showing.
pub fn about_button(ui: &mut Ui, showing: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::CLICK);
    let response = response.on_hover_text("About VT520");
    let v = ui.style().interact(&response);
    if response.hovered() || showing {
        ui.painter().rect_filled(rect, 4.0, v.weak_bg_fill);
    }
    let (c, color) = (rect.center(), if ui.is_enabled() { v.fg_stroke.color } else { ui.visuals().weak_text_color() });
    let painter = ui.painter();
    painter.circle_stroke(c, 8.5, Stroke::new(1.5, color));
    painter.circle_filled(c + Vec2::new(0.0, -4.0), 1.3, color);
    painter.line_segment([c + Vec2::new(0.0, -1.0), c + Vec2::new(0.0, 4.5)], Stroke::new(2.0, color));
    response
}
