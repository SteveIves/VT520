//! Drawing a terminal screen with egui: a glyph atlas built from the bitmap font, one textured
//! quad per character cell, scaled by whole pixels so the bitmaps stay sharp.

use crate::font::BitmapFont;
use eframe::egui::{self, epaint::Mesh, Color32, ColorImage, Context, Pos2, Rect, TextureHandle, TextureOptions, Vec2};
use std::collections::HashMap;
use vt520_core::screen::{Attr, LineAttr};
use vt520_core::Terminal;

const ATLAS_COLUMNS: usize = 32;

/// Pixel size of an atlas holding `n` glyphs of `cw` x `ch`, and the glyphs per row.
pub fn atlas_layout(n: usize, cw: usize, ch: usize) -> (usize, usize, usize) {
    let per_row = ATLAS_COLUMNS.min(n.max(1));
    let rows = n.max(1).div_ceil(per_row);
    (per_row * cw, rows * ch, per_row)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colors {
    pub background: Color32,
    pub normal: Color32,
    pub bold: Color32,
}

impl Colors {
    pub fn white() -> Self {
        Colors { background: Color32::BLACK, normal: Color32::from_gray(190), bold: Color32::WHITE }
    }
    pub fn green() -> Self {
        Colors { background: Color32::BLACK, normal: Color32::from_rgb(0, 170, 40), bold: Color32::from_rgb(90, 255, 120) }
    }
    pub fn amber() -> Self {
        Colors { background: Color32::BLACK, normal: Color32::from_rgb(200, 130, 0), bold: Color32::from_rgb(255, 190, 40) }
    }
    /// Dark text on a light screen, for the UI's light mode.
    pub fn white_on_light() -> Self {
        Colors { background: Color32::from_rgb(248, 248, 244), normal: Color32::from_gray(40), bold: Color32::BLACK }
    }
    pub fn green_on_light() -> Self {
        Colors { background: Color32::from_rgb(214, 240, 218), normal: Color32::from_rgb(0, 100, 25), bold: Color32::from_rgb(0, 55, 10) }
    }
    pub fn amber_on_light() -> Self {
        Colors { background: Color32::from_rgb(255, 236, 196), normal: Color32::from_rgb(130, 80, 0), bold: Color32::from_rgb(75, 42, 0) }
    }
    /// The scheme a profile's "screen colour" names: light text on black in dark mode, and in light
    /// mode the reverse, black-ish text on a pale screen of that colour.
    pub fn by_name(name: &str, light: bool) -> Self {
        match (name, light) {
            ("green", false) => Self::green(),
            ("amber", false) => Self::amber(),
            ("green", true) => Self::green_on_light(),
            ("amber", true) => Self::amber_on_light(),
            (_, false) => Self::white(),
            (_, true) => Self::white_on_light(),
        }
    }
}

pub struct Atlas {
    texture: TextureHandle,
    index: HashMap<char, usize>,
    per_row: usize,
    size: Vec2,
    pub cell_w: usize,
    pub cell_h: usize,
    baseline: usize,
}

impl Atlas {
    pub fn new(ctx: &Context, font: &BitmapFont) -> Atlas {
        let mut chars: Vec<char> = font.chars().collect();
        chars.sort_unstable();
        let (w, h, per_row) = atlas_layout(chars.len(), font.cell_w, font.cell_h);
        let mut rgba = vec![0u8; w * h * 4];
        let mut index = HashMap::new();
        for (i, &c) in chars.iter().enumerate() {
            index.insert(c, i);
            let (ox, oy) = ((i % per_row) * font.cell_w, (i / per_row) * font.cell_h);
            if let Some(g) = font.glyph(c) {
                for y in 0..font.cell_h {
                    for x in 0..font.cell_w {
                        let cov = g.coverage[y * font.cell_w + x];
                        let p = ((oy + y) * w + ox + x) * 4;
                        rgba[p..p + 4].copy_from_slice(&[255, 255, 255, cov]);
                    }
                }
            }
        }
        let image = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
        let texture = ctx.load_texture("vt520-font", image, TextureOptions::NEAREST);
        Atlas {
            texture,
            index,
            per_row,
            size: Vec2::new(w as f32, h as f32),
            cell_w: font.cell_w,
            cell_h: font.cell_h,
            baseline: font.baseline,
        }
    }

    /// UV rectangle of a glyph's cell, or of its top/bottom half.
    fn uv(&self, ch: char, part: Part) -> Option<Rect> {
        let i = *self.index.get(&ch)?;
        let (x, y) = ((i % self.per_row) as f32 * self.cell_w as f32, (i / self.per_row) as f32 * self.cell_h as f32);
        let (h0, h1) = match part {
            Part::Whole => (0.0, self.cell_h as f32),
            Part::Top => (0.0, self.cell_h as f32 / 2.0),
            Part::Bottom => (self.cell_h as f32 / 2.0, self.cell_h as f32),
        };
        Some(Rect::from_min_max(
            Pos2::new(x / self.size.x, (y + h0) / self.size.y),
            Pos2::new((x + self.cell_w as f32) / self.size.x, (y + h1) / self.size.y),
        ))
    }
}

#[derive(Clone, Copy)]
enum Part {
    Whole,
    Top,
    Bottom,
}

pub struct PaintOptions {
    pub scale: f32,
    pub colors: Colors,
    /// Blinking text and cursor are in their "on" phase.
    pub blink_on: bool,
    pub cursor: bool,
    pub selection: Option<crate::selection::Selection>,
    /// How many lines the view is scrolled back from the screen; 0 draws the screen itself.
    pub view_offset: usize,
}

/// Size in points of the screen grid for the given terminal size.
pub fn grid_size(atlas: &Atlas, cols: usize, rows: usize, scale: f32) -> Vec2 {
    Vec2::new(cols as f32 * atlas.cell_w as f32 * scale, rows as f32 * atlas.cell_h as f32 * scale)
}

/// Paint the main display with its top-left corner at `origin`. Returns the characters on screen
/// that the atlas has no glyph for (so the caller can add them), without soft-font characters.
pub fn paint_screen(painter: &egui::Painter, origin: Pos2, atlas: &Atlas, term: &Terminal, opt: &PaintOptions) -> Vec<char> {
    let mut missing: Vec<char> = Vec::new();
    let (cw, ch) = (atlas.cell_w as f32 * opt.scale, atlas.cell_h as f32 * opt.scale);
    let screen_rev = term.reverse_screen();
    let (crow, ccol) = term.cursor();
    let mut mesh = Mesh::with_texture(atlas.texture.id());
    let rows = term.rows();
    let cols = term.cols();
    painter.rect_filled(
        Rect::from_min_size(origin, Vec2::new(cols as f32 * cw, rows as f32 * ch)),
        0.0,
        opt.colors.background,
    );
    let mut fills: Vec<(Rect, Color32)> = Vec::new();
    // The line number at the top of the view; the scroll-back is above the screen's first line.
    let top = term.scrolled_total() - opt.view_offset.min(term.history_len());
    let at_screen = top == term.scrolled_total();
    for row in 0..rows {
        let line = top + row;
        let la = term.line_attr_at_line(line);
        let wide = if la.is_double() { 2.0 } else { 1.0 };
        let part = match la {
            LineAttr::DoubleTop => Part::Top,
            LineAttr::DoubleBottom => Part::Bottom,
            _ => Part::Whole,
        };
        let visible_cols = if la.is_double() { cols / 2 } else { cols };
        for col in 0..visible_cols {
            let cell = &term.cell_at_line(line, col);
            let rect = Rect::from_min_size(
                Pos2::new(origin.x + col as f32 * cw * wide, origin.y + row as f32 * ch),
                Vec2::new(cw * wide, ch),
            );
            let is_cursor = at_screen && opt.cursor && opt.blink_on && term.cursor_visible() && row == crow && col == ccol;
            // DECSCNM, the cell's own reverse attribute and the cursor each invert the cell.
            let selected = opt.selection.is_some_and(|s| s.contains(line, col));
            let reverse = cell.attr.has(Attr::REVERSE) ^ screen_rev ^ is_cursor ^ selected;
            let lit = if cell.attr.has(Attr::BOLD) { opt.colors.bold } else { opt.colors.normal };
            let (fg, bg) = if reverse { (opt.colors.background, lit) } else { (lit, opt.colors.background) };
            if reverse {
                fills.push((rect, bg));
            }
            let hidden = cell.attr.has(Attr::INVISIBLE) || (cell.attr.has(Attr::BLINK) && !opt.blink_on);
            if hidden || cell.ch == ' ' {
                if cell.attr.has(Attr::UNDERLINE) && !hidden {
                    underline(&mut fills, rect, atlas, opt, fg, la);
                }
                continue;
            }
            if let Some(uv) = atlas.uv(cell.ch, part) {
                mesh.add_rect_with_uv(rect, uv, fg);
            } else if let Some(g) = term.drcs_glyph(cell.ch) {
                drcs(&mut fills, rect, g, fg);
            } else if vt520_core::charset::drcs_decode(cell.ch).is_some() {
                // Undefined soft-font character: a reverse question mark.
                fills.push((rect, fg));
                if let Some(uv) = atlas.uv('?', part) {
                    mesh.add_rect_with_uv(rect, uv, opt.colors.background);
                }
            } else {
                missing.push(cell.ch);
            }
            if cell.attr.has(Attr::UNDERLINE) {
                underline(&mut fills, rect, atlas, opt, fg, la);
            }
        }
    }
    for (r, c) in fills {
        painter.rect_filled(r, 0.0, c);
    }
    painter.add(egui::Shape::mesh(mesh));
    missing.sort_unstable();
    missing.dedup();
    missing
}

fn underline(fills: &mut Vec<(Rect, Color32)>, rect: Rect, atlas: &Atlas, opt: &PaintOptions, fg: Color32, la: LineAttr) {
    // Double-height lines show only half a glyph per row, so the underline belongs to the bottom half.
    if la == LineAttr::DoubleTop {
        return;
    }
    let s = opt.scale;
    let y = if la == LineAttr::DoubleBottom {
        rect.min.y + (atlas.baseline as f32 * 2.0 - atlas.cell_h as f32 + 1.0) * s
    } else {
        rect.min.y + (atlas.baseline as f32 + 1.0).min(atlas.cell_h as f32 - 1.0) * s
    };
    fills.push((Rect::from_min_size(Pos2::new(rect.min.x, y), Vec2::new(rect.width(), s)), fg));
}

/// A soft-font glyph drawn as scaled pixels (they are rare, so no atlas).
fn drcs(fills: &mut Vec<(Rect, Color32)>, rect: Rect, g: &vt520_core::drcs::Glyph, fg: Color32) {
    let (gw, gh) = (usize::from(g.width).max(1), usize::from(g.height).max(1));
    let (px, py) = (rect.width() / gw as f32, rect.height() / gh as f32);
    for y in 0..gh {
        for x in 0..gw {
            if g.pixel(x, y) {
                fills.push((
                    Rect::from_min_size(Pos2::new(rect.min.x + x as f32 * px, rect.min.y + y as f32 * py), Vec2::new(px, py)),
                    fg,
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atlas_layout_wraps_at_32_glyphs_a_row() {
        assert_eq!(atlas_layout(10, 8, 16), (80, 16, 10));
        assert_eq!(atlas_layout(32, 8, 16), (256, 16, 32));
        assert_eq!(atlas_layout(33, 8, 16), (256, 32, 32));
        assert_eq!(atlas_layout(0, 8, 16), (8, 16, 1));
    }

    #[test]
    fn colour_schemes_by_name() {
        assert_eq!(Colors::by_name("green", false), Colors::green());
        assert_eq!(Colors::by_name("whatever", false), Colors::white());
    }

    #[test]
    fn light_mode_is_dark_text_on_a_pale_screen() {
        for name in ["white", "green", "amber"] {
            let (dark, light) = (Colors::by_name(name, false), Colors::by_name(name, true));
            assert_eq!(dark.background, Color32::BLACK);
            let luma = |c: Color32| u32::from(c.r()) + u32::from(c.g()) + u32::from(c.b());
            assert!(luma(light.background) > 600, "{name}: the screen is pale");
            assert!(luma(light.normal) < 300 && luma(light.bold) < luma(light.normal), "{name}: the text is dark, bold darker");
        }
        assert_eq!(Colors::by_name("whatever", true), Colors::white_on_light());
    }
}
