//! Soft character sets (DRCS), loaded with DECDLD.

/// A soft-character bitmap. `rows[y]` holds the pixels of row `y`; bit `width-1-x` is column `x`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glyph {
    pub width: u8,
    pub height: u8,
    pub rows: Vec<u16>,
}

impl Glyph {
    pub fn pixel(&self, x: usize, y: usize) -> bool {
        x < usize::from(self.width) && y < self.rows.len() && self.rows[y] >> (usize::from(self.width) - 1 - x) & 1 == 1
    }
}

/// One downloaded soft set (one font buffer variant).
#[derive(Debug, Clone)]
pub struct SoftSet {
    /// Font buffer number 1 or 2 (Pfn).
    pub font_no: u8,
    /// The designator: intermediates followed by the final character.
    pub dscs: Vec<u8>,
    /// Pcss: 0 = 94 characters, 1 = 96 characters.
    pub size96: bool,
    /// Pss: screen size the font is for (0/1 = 80x24, 2 = 132x24, 11 = 80x36, 12 = 132x36, 21 = 80x48, 22 = 132x48).
    pub pss: u8,
    /// Pcmh, the cell height (16 when omitted).
    pub height: u8,
    pub glyphs: Vec<Option<Glyph>>,
}

/// The parameters of a DECDLD control string.
#[derive(Debug, Clone, Copy)]
pub struct LoadParams {
    pub font_no: u8,
    pub start: u8,
    pub erase: u8,
    pub cell_width: u8,
    pub pss: u8,
    pub full_cell: bool,
    pub cell_height: u8,
    pub size96: bool,
}

/// Screen-size class (Pss) for a screen of `cols` columns and `rows` lines.
pub fn pss_for(cols: usize, rows: usize) -> u8 {
    let wide = cols > 80;
    let class = match rows {
        0..=26 => 0,
        27..=42 => 1,
        _ => 2,
    };
    match (class, wide) {
        (0, false) => 0,
        (0, true) => 2,
        (1, false) => 11,
        (1, true) => 12,
        (_, false) => 21,
        (_, true) => 22,
    }
}

fn pss_class(pss: u8) -> u8 {
    if pss == 1 { 0 } else { pss }
}

/// All the soft sets, plus the registry of names that cells refer to.
#[derive(Debug, Default)]
pub struct SoftFonts {
    pub sets: Vec<SoftSet>,
    /// Soft-set names seen in designations or loads; a cell's DRCS code point holds an index into this.
    pub names: Vec<Vec<u8>>,
}

impl SoftFonts {
    pub fn clear(&mut self) {
        self.sets.clear();
        self.names.clear();
    }

    /// Registry index for a name, adding it if new. `None` if the registry is full.
    pub fn name_index(&mut self, dscs: &[u8]) -> Option<u8> {
        if let Some(i) = self.names.iter().position(|n| n == dscs) {
            return Some(i as u8);
        }
        if self.names.len() >= 255 {
            return None;
        }
        self.names.push(dscs.to_vec());
        Some((self.names.len() - 1) as u8)
    }

    /// Is any soft set loaded under this name (and of the given size)?
    pub fn has(&self, dscs: &[u8], size96: bool) -> bool {
        self.sets.iter().any(|s| s.dscs == dscs && s.size96 == size96)
    }

    /// Look up the glyph for registry index `name`, position `pos`, on a screen of this size.
    /// The most recently loaded set with the name wins.
    pub fn glyph(&self, name: u8, pos: u8, cols: usize, rows: usize) -> Option<&Glyph> {
        let dscs = self.names.get(usize::from(name))?;
        let want = pss_for(cols, rows);
        self.sets
            .iter()
            .rev()
            .filter(|s| &s.dscs == dscs && pss_class(s.pss) == want)
            .find_map(|s| s.glyphs.get(usize::from(pos)).and_then(|g| g.as_ref()))
    }

    /// Apply a DECDLD: `data` is everything after the final `{`: the Dscs then the sixel patterns.
    pub fn load(&mut self, p: LoadParams, data: &[u8]) {
        // Dscs: 0-2 intermediates (0x20..=0x2F) then a final (0x30..=0x7E).
        let mut i = 0;
        while i < data.len() && (0x20..=0x2F).contains(&data[i]) {
            i += 1;
        }
        if i > 2 || i >= data.len() || !(0x30..=0x7E).contains(&data[i]) {
            return;
        }
        let dscs = data[..=i].to_vec();
        let patterns = &data[i + 1..];

        let font_no = if p.font_no == 0 {
            // First empty buffer, otherwise buffer 1.
            (1..=2).find(|n| !self.sets.iter().any(|s| s.font_no == *n)).unwrap_or(1)
        } else {
            p.font_no
        };
        let pss = pss_class(p.pss);
        // A different name, height or size for this font number erases the old set in every size.
        let mismatch = self
            .sets
            .iter()
            .any(|s| s.font_no == font_no && (s.dscs != dscs || s.height != p.cell_height || s.size96 != p.size96));
        if mismatch {
            self.sets.retain(|s| s.font_no != font_no);
        }
        match p.erase {
            2 => self.sets.retain(|s| s.dscs != dscs),
            0 => self.sets.retain(|s| !(s.font_no == font_no && pss_class(s.pss) == pss)),
            _ => {}
        }
        let idx = match self.sets.iter().position(|s| s.font_no == font_no && pss_class(s.pss) == pss && s.dscs == dscs) {
            Some(i) => i,
            None => {
                self.sets.push(SoftSet {
                    font_no,
                    dscs: dscs.clone(),
                    size96: p.size96,
                    pss: p.pss,
                    height: p.cell_height,
                    glyphs: vec![None; 96],
                });
                self.sets.len() - 1
            }
        };
        let _ = self.name_index(&dscs);
        let width = p.cell_width;
        let height = p.cell_height;
        let mut pos = usize::from(p.start);
        for pattern in patterns.split(|&b| b == b';') {
            if pos >= 96 {
                break;
            }
            self.sets[idx].glyphs[pos] = Some(decode_sixels(pattern, width, height));
            pos += 1;
        }
        // Move the loaded set to the end so it is "most recently loaded".
        let set = self.sets.remove(idx);
        self.sets.push(set);
    }
}

/// Decode one character's sixel pattern: `?`..`~` are 6 vertical pixels (LSB at the top),
/// `/` starts the next band of six rows.
fn decode_sixels(pattern: &[u8], width: u8, height: u8) -> Glyph {
    let mut rows = vec![0u16; usize::from(height)];
    let (mut x, mut band) = (0usize, 0usize);
    for &b in pattern {
        match b {
            b'/' => {
                x = 0;
                band += 1;
            }
            0x3F..=0x7E => {
                let bits = b - 0x3F;
                for k in 0..6 {
                    let y = band * 6 + k;
                    if bits >> k & 1 == 1 && y < rows.len() && x < usize::from(width) {
                        rows[y] |= 1 << (usize::from(width) - 1 - x);
                    }
                }
                x += 1;
            }
            _ => {}
        }
    }
    Glyph { width, height, rows }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> LoadParams {
        LoadParams { font_no: 1, start: 1, erase: 0, cell_width: 8, pss: 0, full_cell: false, cell_height: 12, size96: false }
    }

    #[test]
    fn sixels_decode_into_columns_and_bands() {
        // `@` sets the top pixel of a column, `A` the second one; `/` starts the next band.
        let g = decode_sixels(b"@A/@", 8, 12);
        assert_eq!(g.rows[0], 0b1000_0000);
        assert_eq!(g.rows[1], 0b0100_0000);
        assert_eq!(g.rows[6], 0b1000_0000);
        assert!(g.pixel(0, 0) && !g.pixel(1, 0) && g.pixel(1, 1));
    }

    #[test]
    fn loads_and_finds_the_latest_set() {
        let mut f = SoftFonts::default();
        f.load(params(), b" @~~;@@");
        let name = f.name_index(b" @").unwrap();
        // Loading starts at position 1 (Pcn = 1), so positions 1 and 2 are defined.
        assert!(f.glyph(name, 0, 80, 24).is_none());
        assert!(f.glyph(name, 1, 80, 24).is_some());
        assert!(f.glyph(name, 2, 80, 24).is_some());
        assert!(f.glyph(name, 1, 132, 24).is_none(), "no variant for 132 columns");
    }

    #[test]
    fn different_name_for_same_font_number_erases_the_old_set() {
        let mut f = SoftFonts::default();
        f.load(params(), b" @~");
        f.load(params(), b" A~");
        assert!(!f.has(b" @", false));
        assert!(f.has(b" A", false));
    }
}
