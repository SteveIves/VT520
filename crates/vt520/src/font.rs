//! Terminal fonts: bitmaps per character, loaded from a BDF file or rasterised from a built-in
//! monospace typeface.
//!
//! No VT520 character ROM dump exists, so the font is a swappable data file. Any monospace BDF font
//! can be dropped in (for example a recreation of the VT220/VT520 font); until then the built-in
//! typeface is rasterised into the same structure, so both go through one rendering path.

use std::collections::HashMap;

/// One character: `w * h` coverage values (0 = background, 255 = fully set), row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlyphBitmap {
    pub coverage: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct BitmapFont {
    pub cell_w: usize,
    pub cell_h: usize,
    /// Rows from the top of the cell to the baseline.
    pub baseline: usize,
    glyphs: HashMap<char, GlyphBitmap>,
}

#[derive(Debug)]
pub enum FontError {
    Io(std::io::Error),
    Parse(String),
}

impl std::fmt::Display for FontError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FontError::Io(e) => write!(f, "{e}"),
            FontError::Parse(m) => write!(f, "{m}"),
        }
    }
}

impl BitmapFont {
    pub fn glyph(&self, ch: char) -> Option<&GlyphBitmap> {
        self.glyphs.get(&ch)
    }

    pub fn chars(&self) -> impl Iterator<Item = char> + '_ {
        self.glyphs.keys().copied()
    }

    /// Parse a BDF (Glyph Bitmap Distribution Format) font. The cell is the font bounding box;
    /// each glyph is placed in it by its own bounding box offsets.
    pub fn from_bdf(text: &str) -> Result<BitmapFont, FontError> {
        let mut fbb: Option<(i32, i32, i32, i32)> = None;
        let mut ascent: Option<i32> = None;
        let mut raw: Vec<(char, (i32, i32, i32, i32), Vec<Vec<u8>>)> = Vec::new();

        let mut enc: Option<i32> = None;
        let mut bbx: Option<(i32, i32, i32, i32)> = None;
        let mut rows: Option<Vec<Vec<u8>>> = None;

        let nums = |rest: &str| -> Option<Vec<i32>> { rest.split_whitespace().map(|n| n.parse().ok()).collect() };
        for line in text.lines() {
            let line = line.trim();
            if let Some(r) = rows.as_mut() {
                if line == "ENDCHAR" {
                    if let (Some(e), Some(b)) = (enc, bbx) {
                        if let Some(c) = u32::try_from(e).ok().and_then(char::from_u32) {
                            raw.push((c, b, rows.take().unwrap_or_default()));
                        }
                    }
                    rows = None;
                    enc = None;
                    bbx = None;
                } else {
                    let mut bits = Vec::new();
                    for pair in line.as_bytes().chunks(2) {
                        let h = std::str::from_utf8(pair).ok().and_then(|p| u8::from_str_radix(p, 16).ok());
                        let h = h.ok_or_else(|| FontError::Parse(format!("bad bitmap row {line:?}")))?;
                        for k in 0..8 {
                            bits.push(h >> (7 - k) & 1);
                        }
                    }
                    r.push(bits);
                }
                continue;
            }
            let (key, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            match key {
                "FONTBOUNDINGBOX" => {
                    let n = nums(rest).filter(|n| n.len() == 4).ok_or_else(|| FontError::Parse("bad FONTBOUNDINGBOX".into()))?;
                    fbb = Some((n[0], n[1], n[2], n[3]));
                }
                "FONT_ASCENT" => ascent = rest.trim().parse().ok(),
                "ENCODING" => enc = rest.split_whitespace().next().and_then(|n| n.parse().ok()),
                "BBX" => bbx = nums(rest).filter(|n| n.len() == 4).map(|n| (n[0], n[1], n[2], n[3])),
                "BITMAP" => rows = Some(Vec::new()),
                _ => {}
            }
        }
        let (fw, fh, fx, fy) = fbb.ok_or_else(|| FontError::Parse("no FONTBOUNDINGBOX".into()))?;
        if fw <= 0 || fh <= 0 || fw > 64 || fh > 64 {
            return Err(FontError::Parse(format!("unsupported cell size {fw}x{fh}")));
        }
        // Rows from the top of the box to the baseline (y = 0 in BDF is the baseline).
        let top = fy + fh;
        let baseline = ascent.map_or(top, |a| a.min(top)).max(0) as usize;
        let (cw, ch) = (fw as usize, fh as usize);
        let mut glyphs = HashMap::new();
        for (c, (w, h, x, y), bits) in raw {
            let mut cov = vec![0u8; cw * ch];
            for (ry, row) in bits.iter().enumerate().take(h.max(0) as usize) {
                // Row ry of the glyph sits at BDF y = y + h - 1 - ry; cell row 0 is BDF y = top - 1.
                let cy = top - 1 - (y + h - 1 - ry as i32);
                if cy < 0 || cy >= ch as i32 {
                    continue;
                }
                for cx_in in 0..w.max(0) as usize {
                    if row.get(cx_in).copied().unwrap_or(0) == 1 {
                        let cx = x - fx + cx_in as i32;
                        if (0..cw as i32).contains(&cx) {
                            cov[cy as usize * cw + cx as usize] = 255;
                        }
                    }
                }
            }
            glyphs.insert(c, GlyphBitmap { coverage: cov });
        }
        if glyphs.is_empty() {
            return Err(FontError::Parse("font has no glyphs".into()));
        }
        Ok(BitmapFont { cell_w: cw, cell_h: ch, baseline: baseline.min(ch), glyphs })
    }

    pub fn load_bdf(path: &std::path::Path) -> Result<BitmapFont, FontError> {
        let text = std::fs::read_to_string(path).map_err(FontError::Io)?;
        Self::from_bdf(&text)
    }

    /// Rasterise the built-in monospace typeface into a `cell_w` x `cell_h` cell for the characters in
    /// `wanted` that it contains.
    pub fn builtin(cell_w: usize, cell_h: usize, wanted: impl IntoIterator<Item = char>) -> BitmapFont {
        Self::from_ttf(epaint_default_fonts::HACK_REGULAR, cell_w, cell_h, wanted).expect("built-in font parses")
    }

    /// Rasterise the wanted characters from TrueType/OpenType data into `cell_w` x `cell_h` cells.
    /// Characters the font lacks are left out.
    pub fn from_ttf(data: &[u8], cell_w: usize, cell_h: usize, wanted: impl IntoIterator<Item = char>) -> Result<BitmapFont, FontError> {
        use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
        let font = FontRef::try_from_slice(data).map_err(|e| FontError::Parse(format!("not a usable font file: {e}")))?;
        // Choose the scale so that ascent + descent fills the cell height.
        let unit = PxScale::from(100.0);
        let u = font.as_scaled(unit);
        let height_per_100 = u.ascent() - u.descent();
        let scale = PxScale::from(100.0 * cell_h as f32 / height_per_100);
        let scaled = font.as_scaled(scale);
        let baseline = scaled.ascent().round().clamp(0.0, cell_h as f32) as usize;
        // Stretch horizontally so the advance matches the cell width.
        let adv = scaled.h_advance(font.glyph_id('M'));
        let sx = cell_w as f32 / adv;
        let mut glyphs = HashMap::new();
        for c in wanted {
            let id = font.glyph_id(c);
            if id.0 == 0 && c != ' ' {
                continue;
            }
            let mut cov = vec![0u8; cell_w * cell_h];
            let glyph = id.with_scale_and_position(PxScale { x: scale.x * sx, y: scale.y }, ab_glyph::point(0.0, scaled.ascent()));
            if let Some(outlined) = font.outline_glyph(glyph) {
                let b = outlined.px_bounds();
                outlined.draw(|x, y, v| {
                    let px = b.min.x as i32 + x as i32;
                    let py = b.min.y as i32 + y as i32;
                    if (0..cell_w as i32).contains(&px) && (0..cell_h as i32).contains(&py) {
                        let i = py as usize * cell_w + px as usize;
                        cov[i] = cov[i].max((v * 255.0).round() as u8);
                    }
                });
            }
            glyphs.insert(c, GlyphBitmap { coverage: cov });
        }
        // The DEC Special Graphics "scan line" characters (U+23BA..U+23BD) are rarely in fonts, so
        // draw any that are missing: a full-width line at scan 1, 3, 7 or 9 of the 9 scans a cell has.
        for (c, scan) in [('\u{23ba}', 0usize), ('\u{23bb}', 2), ('\u{23bc}', 6), ('\u{23bd}', 8)] {
            glyphs.entry(c).or_insert_with(|| {
                let mut cov = vec![0u8; cell_w * cell_h];
                let y = (scan * (cell_h - 1) + 4) / 8;
                let thickness = (cell_h / 16).max(1);
                for row in y..(y + thickness).min(cell_h) {
                    cov[row * cell_w..(row + 1) * cell_w].fill(255);
                }
                GlyphBitmap { coverage: cov }
            });
        }
        Ok(BitmapFont { cell_w, cell_h, baseline, glyphs })
    }
}

/// Every character the core can produce from its character sets, plus printable ASCII and Latin-1.
pub fn wanted_characters() -> Vec<char> {
    use vt520_core::charset::{Charset, Nrc};
    let sets = [
        Charset::Ascii,
        Charset::DecSpecial,
        Charset::DecSupplemental,
        Charset::DecTechnical,
        Charset::Latin1,
        Charset::Latin2,
        Charset::Latin5,
        Charset::LatinCyrillic,
        Charset::IsoGreek,
        Charset::IsoHebrew,
        Charset::Uk,
        Charset::Nrcs(Nrc::Finnish),
        Charset::Nrcs(Nrc::French),
        Charset::Nrcs(Nrc::FrenchCanadian),
        Charset::Nrcs(Nrc::German),
        Charset::Nrcs(Nrc::Italian),
        Charset::Nrcs(Nrc::NorwegianDanish),
        Charset::Nrcs(Nrc::Portuguese),
        Charset::Nrcs(Nrc::Spanish),
        Charset::Nrcs(Nrc::Swedish),
        Charset::Nrcs(Nrc::Swiss),
        Charset::Nrcs(Nrc::Hebrew),
    ];
    let mut out: Vec<char> = (0x20u32..0x7F).chain(0xA0..0x100).filter_map(char::from_u32).collect();
    for set in sets {
        for code in (0x20u8..0x7F).chain(0xA0..=0xFF) {
            out.push(set.map(code));
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const BDF: &str = "STARTFONT 2.1\nFONT test\nSIZE 8 75 75\nFONTBOUNDINGBOX 8 8 0 -2\nSTARTPROPERTIES 2\nFONT_ASCENT 6\nFONT_DESCENT 2\nENDPROPERTIES\nCHARS 2\n\
STARTCHAR A\nENCODING 65\nSWIDTH 600 0\nDWIDTH 8 0\nBBX 8 8 0 -2\nBITMAP\n18\n24\n42\n42\n7E\n42\n42\n00\nENDCHAR\n\
STARTCHAR dot\nENCODING 46\nDWIDTH 8 0\nBBX 2 2 3 0\nBITMAP\nC0\nC0\nENDCHAR\nENDFONT\n";

    #[test]
    fn parses_a_bdf_font() {
        let f = BitmapFont::from_bdf(BDF).unwrap();
        assert_eq!((f.cell_w, f.cell_h, f.baseline), (8, 8, 6));
        assert_eq!(f.chars().count(), 2);
        let a = f.glyph('A').unwrap();
        // First row of the bitmap is 0x18: columns 3 and 4.
        let row0: Vec<bool> = a.coverage[..8].iter().map(|&v| v > 0).collect();
        assert_eq!(row0, [false, false, false, true, true, false, false, false]);
    }

    #[test]
    fn glyph_offsets_place_it_on_the_baseline() {
        let f = BitmapFont::from_bdf(BDF).unwrap();
        let dot = f.glyph('.').unwrap();
        // BBX 2 2 3 0: the two rows sit just above the baseline (cell rows 4 and 5), at columns 3 and 4.
        let on: Vec<(usize, usize)> = (0..8)
            .flat_map(|y| (0..8).map(move |x| (x, y)))
            .filter(|&(x, y)| dot.coverage[y * 8 + x] > 0)
            .collect();
        assert_eq!(on, [(3, 4), (4, 4), (3, 5), (4, 5)]);
    }

    #[test]
    fn ttf_data_is_rasterised_and_garbage_is_rejected() {
        let f = BitmapFont::from_ttf(epaint_default_fonts::HACK_REGULAR, 10, 20, ['A', ' ', '\u{4e2d}']).unwrap();
        assert!(f.glyph('A').unwrap().coverage.iter().any(|&c| c > 128), "A has ink");
        assert!(f.glyph(' ').is_some());
        assert!(f.glyph('\u{4e2d}').is_none(), "Hack has no CJK glyphs, so none is made");
        assert!(BitmapFont::from_ttf(b"not a font", 10, 20, ['A']).is_err());
    }

    /// VT100 line drawing (DEC Special Graphics, `ESC ( 0`) must have a glyph for every box and
    /// line character in the built-in font, or those characters would draw as blanks.
    #[test]
    fn builtin_font_has_the_line_drawing_glyphs() {
        use vt520_core::charset::Charset;
        let f = BitmapFont::builtin(10, 20, wanted_characters());
        let missing: Vec<(u8, char)> = (0x6Au8..=0x78)
            .map(|b| (b, Charset::DecSpecial.map(b)))
            .filter(|(_, c)| f.glyph(*c).is_none_or(|g| g.coverage.iter().all(|&v| v == 0)))
            .collect();
        assert!(missing.is_empty(), "no ink for line-drawing codes {missing:?}");
    }

    #[test]
    fn rejects_bad_fonts() {
        assert!(BitmapFont::from_bdf("nonsense").is_err());
        assert!(BitmapFont::from_bdf("FONTBOUNDINGBOX 8 8 0 0\n").is_err());
    }

    #[test]
    fn builtin_font_covers_ascii_and_draws_something() {
        let f = BitmapFont::builtin(10, 16, wanted_characters());
        let a = f.glyph('A').expect("A");
        assert!(a.coverage.iter().any(|&v| v > 128));
        let space = f.glyph(' ').expect("space");
        assert!(space.coverage.iter().all(|&v| v == 0));
        assert!(f.glyph('\u{E9}').is_some(), "é");
    }

    #[test]
    fn wanted_characters_include_the_charset_glyphs() {
        let w = wanted_characters();
        for c in ['A', 'é', '─', 'π', 'Ä', 'Ж', 'א'] {
            assert!(w.contains(&c), "{c}");
        }
    }
}
