//! Drawing a terminal screen with egui: a glyph atlas built from the bitmap font, one textured
//! quad per character cell, scaled by whole pixels so the bitmaps stay sharp.

use crate::font::BitmapFont;
use eframe::egui::{self, epaint::Mesh, Color32, ColorImage, Context, Pos2, Rect, TextureHandle, TextureOptions, Vec2};
use std::collections::HashMap;
use crate::palette;
use vt520_core::screen::{Attr, Color, LineAttr};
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

/// How the colours a host asks for with SGR are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorMode {
    /// Show SGR colours at all; off gives the strict monochrome VT520.
    pub ansi: bool,
    /// Bold text in one of the colours 0-7 is drawn in its bright form (colours 8-15).
    pub bold_bright: bool,
    /// The screen is the pale light-mode one, so text colours come from the darker palette.
    pub light: bool,
}

impl ColorMode {
    #[cfg(test)]
    pub const MONOCHROME: ColorMode = ColorMode { ansi: false, bold_bright: true, light: false };
}

/// The foreground and background a cell is drawn with, before reverse video swaps them.
/// Default colours come from the screen scheme (`scheme`): the phosphor tint of a green or amber
/// screen stays on cells that ask for no colour.
pub fn cell_colors(attr: Attr, scheme: &Colors, mode: ColorMode) -> (Color32, Color32) {
    let bold = attr.has(Attr::BOLD);
    let default_fg = if bold { scheme.bold } else { scheme.normal };
    if !mode.ansi {
        return (default_fg, scheme.background);
    }
    // Text over the default (pale) background uses the dark palette in light mode; text on a colour
    // chosen by the host keeps the normal one, which is what that host designed its pair for.
    let fg_on_light = mode.light && attr.bg == Color::Default;
    let fg = palette::resolve(attr.fg, bold && mode.bold_bright, fg_on_light).unwrap_or(default_fg);
    let bg = palette::resolve(attr.bg, false, false).unwrap_or(scheme.background);
    (fg, bg)
}

pub struct PaintOptions {
    pub scale: f32,
    pub colors: Colors,
    pub color_mode: ColorMode,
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
    let rows = term.rows();
    let cols = term.cols();
    painter.rect_filled(
        Rect::from_min_size(origin, Vec2::new(cols as f32 * cw, rows as f32 * ch)),
        0.0,
        opt.colors.background,
    );
    // The line number at the top of the view; the scroll-back is above the screen's first line.
    let top = term.scrolled_total() - opt.view_offset.min(term.history_len());
    let at_screen = top == term.scrolled_total();
    for row in 0..rows {
        // Each row is painted on its own, with its own clip rectangle, so that it is a primitive of its own. The CPU
        // renderer keeps what it has drawn for each primitive and redraws only those that changed: a character typed
        // redraws one row, not the whole screen. (The rows do not overlap, so the order among them does not matter.)
        let mut mesh = Mesh::with_texture(atlas.texture.id());
        let mut fills: Vec<(Rect, Color32)> = Vec::new();
        // Cell backgrounds are painted first, so underlines and soft-font pixels land on top of them.
        let mut backgrounds: Vec<(Rect, Color32)> = Vec::new();
        let line = top + row;
        let la = term.line_attr_at_line(line);
        let wide = if la.is_double() { 2.0 } else { 1.0 };
        let part = match la {
            LineAttr::DoubleTop => Part::Top,
            LineAttr::DoubleBottom => Part::Bottom,
            _ => Part::Whole,
        };
        let visible_cols = if la.is_double() { cols / 2 } else { cols };
        // A run of neighbouring cells with the same non-default background is drawn as one rectangle.
        let mut run: Option<(Rect, Color32)> = None;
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
            let (lit, cell_bg) = cell_colors(cell.attr, &opt.colors, opt.color_mode);
            let (fg, bg) = if reverse { (cell_bg, lit) } else { (lit, cell_bg) };
            if bg != opt.colors.background {
                match &mut run {
                    Some((r, c)) if *c == bg && r.max.x == rect.min.x => r.max.x = rect.max.x,
                    _ => {
                        backgrounds.extend(run.take());
                        run = Some((rect, bg));
                    }
                }
            } else {
                backgrounds.extend(run.take());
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
                    mesh.add_rect_with_uv(rect, uv, bg);
                }
            } else {
                missing.push(cell.ch);
            }
            if cell.attr.has(Attr::UNDERLINE) {
                underline(&mut fills, rect, atlas, opt, fg, la);
            }
        }
        backgrounds.extend(run.take());
        let band = Rect::from_min_size(Pos2::new(origin.x, origin.y + row as f32 * ch), Vec2::new(cols as f32 * cw, ch));
        let row_painter = painter.with_clip_rect(band.intersect(painter.clip_rect()));
        for (r, c) in backgrounds {
            row_painter.rect_filled(r, 0.0, c);
        }
        for (r, c) in fills {
            row_painter.rect_filled(r, 0.0, c);
        }
        row_painter.add(egui::Shape::mesh(mesh));
    }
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

    fn attr(flags: u8, fg: Color, bg: Color) -> Attr {
        Attr { flags, fg, bg }
    }

    const COLOUR: ColorMode = ColorMode { ansi: true, bold_bright: true, light: false };

    #[test]
    fn cells_without_a_colour_keep_the_screen_scheme_and_its_tint() {
        for name in ["white", "green", "amber"] {
            let scheme = Colors::by_name(name, false);
            assert_eq!(cell_colors(Attr::default(), &scheme, COLOUR), (scheme.normal, scheme.background));
            let bold = attr(Attr::BOLD, Color::Default, Color::Default);
            assert_eq!(cell_colors(bold, &scheme, COLOUR), (scheme.bold, scheme.background));
        }
    }

    #[test]
    fn a_cell_that_asks_for_colour_overrides_the_tint() {
        let green = Colors::green();
        let (fg, bg) = cell_colors(attr(0, Color::Indexed(1), Color::Indexed(4)), &green, COLOUR);
        assert_eq!((fg, bg), (palette::STANDARD[1], palette::STANDARD[4]));
        // Only the colour that was asked for changes.
        let (fg, bg) = cell_colors(attr(0, Color::Default, Color::Rgb(1, 2, 3)), &green, COLOUR);
        assert_eq!((fg, bg), (green.normal, Color32::from_rgb(1, 2, 3)));
    }

    #[test]
    fn bold_brightens_a_standard_foreground_only_when_asked() {
        let scheme = Colors::white();
        let bold_red = attr(Attr::BOLD, Color::Indexed(1), Color::Default);
        assert_eq!(cell_colors(bold_red, &scheme, COLOUR).0, palette::STANDARD[9]);
        let plain = ColorMode { bold_bright: false, ..COLOUR };
        assert_eq!(cell_colors(bold_red, &scheme, plain).0, palette::STANDARD[1]);
        let bold_bg = attr(Attr::BOLD, Color::Default, Color::Indexed(1));
        assert_eq!(cell_colors(bold_bg, &scheme, COLOUR).1, palette::STANDARD[1], "never the background");
    }

    #[test]
    fn colour_is_ignored_when_ansi_colours_are_off() {
        let scheme = Colors::amber();
        let a = attr(Attr::BOLD, Color::Indexed(1), Color::Rgb(9, 9, 9));
        assert_eq!(cell_colors(a, &scheme, ColorMode::MONOCHROME), (scheme.bold, scheme.background));
    }

    #[test]
    fn light_mode_uses_the_dark_palette_for_text_on_the_pale_screen_only() {
        let scheme = Colors::white_on_light();
        let light = ColorMode { light: true, ..COLOUR };
        let yellow = attr(0, Color::Indexed(3), Color::Default);
        assert_eq!(cell_colors(yellow, &scheme, light).0, palette::ON_LIGHT[3]);
        // With a background the host chose, the normal palette is kept.
        let on_blue = attr(0, Color::Indexed(7), Color::Indexed(4));
        assert_eq!(cell_colors(on_blue, &scheme, light), (palette::STANDARD[7], palette::STANDARD[4]));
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
