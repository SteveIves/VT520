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
        let x = ui.interact(x_rect, id.with("close"), Sense::click());
        if x.hovered() {
            ui.painter().rect_filled(x_rect, 3.0, style.border);
        }
        ui.painter().text(x_rect.center(), egui::Align2::CENTER_CENTER, "\u{d7}", font, color);
        out.closed = x.on_hover_text("Close").clicked();
        out.clicked &= !out.closed;
    }
    out.response = Some(body);
    out
}
