//! Character sets: map a received byte to the glyph (as Unicode) to display.
//!
//! Implemented: US ASCII, DEC Special Graphics, DEC Supplemental, DEC Technical, the ISO 96-character
//! supplemental sets (Latin-1, Latin-2, Latin-5, Greek, Hebrew, Latin/Cyrillic), the 7-bit national
//! replacement sets (NRCS) and soft character sets (DRCS, shown as private-use code points that the
//! terminal resolves to bitmaps).
//!
//! Not implemented: the DEC 94-character Greek, Hebrew, Turkish and Cyrillic sets, and the Turkish, Greek,
//! Russian and SCS NRCS. The manual only gives their tables as figures; see docs/CHARSETS.md.

/// First code point of the private-use range used for soft-set (DRCS) characters.
/// A DRCS character is `DRCS_BASE + set_index * 128 + position`, position 0..=95.
pub const DRCS_BASE: u32 = 0xF0000;

/// 7-bit national replacement character sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nrc {
    Finnish,
    French,
    FrenchCanadian,
    German,
    Italian,
    NorwegianDanish,
    Portuguese,
    Spanish,
    Swedish,
    Swiss,
    Hebrew,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Charset {
    /// US ASCII (`B`).
    Ascii,
    /// DEC Special Graphics / line drawing (`0`).
    DecSpecial,
    /// DEC Supplemental Graphic, also called DEC MCS (`%5` / `<`).
    DecSupplemental,
    /// DEC Technical (`>`).
    DecTechnical,
    /// ISO Latin-1 supplemental (`A` when designated to G1-G3).
    Latin1,
    /// ISO Latin-2 supplemental (`B`, 96-character).
    Latin2,
    /// ISO Latin-5 supplemental (`M`, 96-character).
    Latin5,
    /// ISO Latin/Cyrillic (`L`, 96-character).
    LatinCyrillic,
    /// ISO Greek supplemental (`F`, 96-character).
    IsoGreek,
    /// ISO Hebrew supplemental (`H`, 96-character).
    IsoHebrew,
    /// United Kingdom (`A` when designated to G0).
    Uk,
    /// A 7-bit national replacement set.
    Nrcs(Nrc),
    /// A soft character set: index into the terminal's registry of soft-set names.
    Drcs(u8),
}

/// Placeholder shown for codes a set leaves undefined.
const UNDEFINED: char = ' ';

impl Charset {
    /// Map `code` (0x20..=0x7F for 7-bit use, 0xA0..=0xFF in GR) to its glyph.
    pub fn map(self, code: u8) -> char {
        let low = code & 0x7F;
        match self {
            Charset::Ascii => char::from(low),
            Charset::Uk => {
                if low == b'#' {
                    '£'
                } else {
                    char::from(low)
                }
            }
            Charset::DecSpecial => dec_special(low),
            Charset::DecTechnical => dec_technical(low),
            Charset::Latin1 => high96(code, |c| char::from(c)),
            Charset::Latin2 => high96(code, latin2),
            Charset::Latin5 => high96(code, latin5),
            Charset::LatinCyrillic => high96(code, latin_cyrillic),
            Charset::IsoGreek => high96(code, iso_greek),
            Charset::IsoHebrew => high96(code, iso_hebrew),
            Charset::DecSupplemental => dec_supplemental(code),
            Charset::Nrcs(n) => nrcs(n, low),
            Charset::Drcs(i) => {
                if low < 0x20 || low == 0x7F {
                    char::from(low)
                } else {
                    char::from_u32(DRCS_BASE + u32::from(i) * 128 + u32::from(low - 0x20)).unwrap_or(UNDEFINED)
                }
            }
        }
    }

    /// Is this a 96-character set (can only be designated into G1-G3)?
    pub fn is_96(self) -> bool {
        matches!(
            self,
            Charset::Latin1
                | Charset::Latin2
                | Charset::Latin5
                | Charset::LatinCyrillic
                | Charset::IsoGreek
                | Charset::IsoHebrew
        )
    }
}

/// Decode a DRCS code point into (set index, position 0..=95).
pub fn drcs_decode(ch: char) -> Option<(u8, u8)> {
    let c = ch as u32;
    if !(DRCS_BASE..DRCS_BASE + 256 * 128).contains(&c) {
        return None;
    }
    let off = c - DRCS_BASE;
    let pos = (off % 128) as u8;
    (pos < 96).then_some(((off / 128) as u8, pos))
}

/// A 96-character set seen through GL or GR: positions 0x20..=0x7F and 0xA0..=0xFF both address it.
fn high96(code: u8, f: impl Fn(u8) -> char) -> char {
    let c = if code < 0x80 { code.wrapping_add(0x80) } else { code };
    if c < 0xA0 { UNDEFINED } else { f(c) }
}

fn dec_special(code: u8) -> char {
    match code {
        0x5F => ' ',
        0x60 => '◆',
        0x61 => '▒',
        0x62 => '␉',
        0x63 => '␌',
        0x64 => '␍',
        0x65 => '␊',
        0x66 => '°',
        0x67 => '±',
        0x68 => '␤',
        0x69 => '␋',
        0x6A => '┘',
        0x6B => '┐',
        0x6C => '┌',
        0x6D => '└',
        0x6E => '┼',
        0x6F => '⎺',
        0x70 => '⎻',
        0x71 => '─',
        0x72 => '⎼',
        0x73 => '⎽',
        0x74 => '├',
        0x75 => '┤',
        0x76 => '┴',
        0x77 => '┬',
        0x78 => '│',
        0x79 => '≤',
        0x7A => '≥',
        0x7B => 'π',
        0x7C => '≠',
        0x7D => '£',
        0x7E => '·',
        c => char::from(c),
    }
}

/// DEC Technical. TODO(verify): reconstructed from the published table; the manual shows it only as a figure.
fn dec_technical(code: u8) -> char {
    match code {
        0x21 => '⎷',
        0x22 => '┌',
        0x23 => '─',
        0x24 => '⌠',
        0x25 => '⌡',
        0x26 => '│',
        0x27 => '⎡',
        0x28 => '⎣',
        0x29 => '⎤',
        0x2A => '⎦',
        0x2B => '⎛',
        0x2C => '⎝',
        0x2D => '⎞',
        0x2E => '⎠',
        0x2F => '⎨',
        0x30 => '⎬',
        0x3C => '≤',
        0x3D => '≠',
        0x3E => '≥',
        0x3F => '∫',
        0x40 => '∴',
        0x41 => '∝',
        0x42 => '∞',
        0x43 => '÷',
        0x44 => 'Δ',
        0x45 => '∇',
        0x46 => 'Φ',
        0x47 => 'Γ',
        0x48 => '∼',
        0x49 => '≃',
        0x4A => 'Θ',
        0x4B => '×',
        0x4C => 'Λ',
        0x4D => '⇔',
        0x4E => '⇒',
        0x4F => '≡',
        0x50 => 'Π',
        0x51 => 'Ψ',
        0x53 => 'Σ',
        0x56 => '√',
        0x57 => 'Ω',
        0x58 => 'Ξ',
        0x59 => 'Υ',
        0x5A => '⊂',
        0x5B => '⊃',
        0x5C => '∩',
        0x5D => '∪',
        0x5E => '∧',
        0x5F => '∨',
        0x60 => '¬',
        0x61 => 'α',
        0x62 => 'β',
        0x63 => 'χ',
        0x64 => 'δ',
        0x65 => 'ε',
        0x66 => 'φ',
        0x67 => 'γ',
        0x68 => 'η',
        0x69 => 'ι',
        0x6A => 'θ',
        0x6B => 'κ',
        0x6C => 'λ',
        0x6E => 'ν',
        0x6F => '∂',
        0x70 => 'π',
        0x71 => 'ψ',
        0x72 => 'ρ',
        0x73 => 'σ',
        0x74 => 'τ',
        0x76 => 'ƒ',
        0x77 => 'ω',
        0x78 => 'ξ',
        0x79 => 'υ',
        0x7A => 'ζ',
        0x7B => '←',
        0x7C => '↑',
        0x7D => '→',
        0x7E => '↓',
        c if (0x20..0x7F).contains(&c) => UNDEFINED,
        c => char::from(c),
    }
}

fn dec_supplemental(code: u8) -> char {
    let c = if code < 0x80 { code.wrapping_add(0x80) } else { code };
    match c {
        0xA4 | 0xA6 | 0xAC | 0xAD | 0xAE | 0xAF | 0xB4 | 0xB8 | 0xBE | 0xD0 | 0xDE | 0xF0 | 0xFE | 0xFF => UNDEFINED,
        0xA8 => '¤',
        0xD7 => 'Œ',
        0xDD => 'Ÿ',
        0xF7 => 'œ',
        0xFD => 'ÿ',
        c => char::from(c),
    }
}

fn latin2(c: u8) -> char {
    const HI: [char; 96] = [
        '\u{A0}', 'Ą', '˘', 'Ł', '¤', 'Ľ', 'Ś', '§', '¨', 'Š', 'Ş', 'Ť', 'Ź', '\u{AD}', 'Ž', 'Ż', //
        '°', 'ą', '˛', 'ł', '´', 'ľ', 'ś', 'ˇ', '¸', 'š', 'ş', 'ť', 'ź', '˝', 'ž', 'ż', //
        'Ŕ', 'Á', 'Â', 'Ă', 'Ä', 'Ĺ', 'Ć', 'Ç', 'Č', 'É', 'Ę', 'Ë', 'Ě', 'Í', 'Î', 'Ď', //
        'Đ', 'Ń', 'Ň', 'Ó', 'Ô', 'Ő', 'Ö', '×', 'Ř', 'Ů', 'Ú', 'Ű', 'Ü', 'Ý', 'Ţ', 'ß', //
        'ŕ', 'á', 'â', 'ă', 'ä', 'ĺ', 'ć', 'ç', 'č', 'é', 'ę', 'ë', 'ě', 'í', 'î', 'ď', //
        'đ', 'ń', 'ň', 'ó', 'ô', 'ő', 'ö', '÷', 'ř', 'ů', 'ú', 'ű', 'ü', 'ý', 'ţ', '˙',
    ];
    HI[usize::from(c - 0xA0)]
}

fn latin5(c: u8) -> char {
    match c {
        0xD0 => 'Ğ',
        0xDD => 'İ',
        0xDE => 'Ş',
        0xF0 => 'ğ',
        0xFD => 'ı',
        0xFE => 'ş',
        c => char::from(c),
    }
}

fn latin_cyrillic(c: u8) -> char {
    let u = match c {
        0xA0 => 0xA0,
        0xA1..=0xAC => 0x401 + u32::from(c - 0xA1),
        0xAD => 0xAD,
        0xAE | 0xAF => 0x40E + u32::from(c - 0xAE),
        0xB0..=0xEF => 0x410 + u32::from(c - 0xB0),
        0xF0 => 0x2116,
        0xF1..=0xFC => 0x451 + u32::from(c - 0xF1),
        0xFD => 0xA7,
        _ => 0x45E + u32::from(c - 0xFE),
    };
    char::from_u32(u).unwrap_or(UNDEFINED)
}

fn iso_greek(c: u8) -> char {
    let u = match c {
        0xA1 => 0x2018,
        0xA2 => 0x2019,
        0xAF => 0x2015,
        0xB4 => 0x384,
        0xB5 => 0x385,
        0xB6 => 0x386,
        0xB8..=0xBA => 0x388 + u32::from(c - 0xB8),
        0xBC => 0x38C,
        0xBE | 0xBF => 0x38E + u32::from(c - 0xBE),
        0xC0..=0xD1 | 0xD3..=0xFE => 0x2D0 + u32::from(c),
        0xAE | 0xD2 | 0xFF | 0xA4 | 0xA5 | 0xAA => return UNDEFINED,
        c => u32::from(c),
    };
    char::from_u32(u).unwrap_or(UNDEFINED)
}

fn iso_hebrew(c: u8) -> char {
    let u = match c {
        0xAA => 0xD7,
        0xBA => 0xF7,
        0xDF => 0x2017,
        0xE0..=0xFA => 0x5D0 + u32::from(c - 0xE0),
        0xFD => 0x200E,
        0xFE => 0x200F,
        0xA1 | 0xBF..=0xDE | 0xFB..=0xFC | 0xFF => return UNDEFINED,
        c => u32::from(c),
    };
    char::from_u32(u).unwrap_or(UNDEFINED)
}

/// National replacement sets. The positions replaced are the standard twelve:
/// `# @ [ \ ] ^ _ ` { | } ~`. Tables follow DEC STD 070 as published for the VT220/VT520.
fn nrcs(n: Nrc, code: u8) -> char {
    // (position, replacement) pairs; everything else is US ASCII.
    let table: &[(u8, char)] = match n {
        Nrc::Finnish => &[
            (b'[', 'Ä'), (b'\\', 'Ö'), (b']', 'Å'), (b'^', 'Ü'), (b'`', 'é'),
            (b'{', 'ä'), (b'|', 'ö'), (b'}', 'å'), (b'~', 'ü'),
        ],
        Nrc::French => &[
            (b'#', '£'), (b'@', 'à'), (b'[', '°'), (b'\\', 'ç'), (b']', '§'),
            (b'{', 'é'), (b'|', 'ù'), (b'}', 'è'), (b'~', '¨'),
        ],
        Nrc::FrenchCanadian => &[
            (b'@', 'à'), (b'[', 'â'), (b'\\', 'ç'), (b']', 'ê'), (b'^', 'î'), (b'`', 'ô'),
            (b'{', 'é'), (b'|', 'ù'), (b'}', 'è'), (b'~', 'û'),
        ],
        Nrc::German => &[
            (b'@', '§'), (b'[', 'Ä'), (b'\\', 'Ö'), (b']', 'Ü'),
            (b'{', 'ä'), (b'|', 'ö'), (b'}', 'ü'), (b'~', 'ß'),
        ],
        Nrc::Italian => &[
            (b'#', '£'), (b'@', '§'), (b'[', '°'), (b'\\', 'ç'), (b']', 'é'), (b'`', 'ù'),
            (b'{', 'à'), (b'|', 'ò'), (b'}', 'è'), (b'~', 'ì'),
        ],
        Nrc::NorwegianDanish => &[
            (b'@', 'Ä'), (b'[', 'Æ'), (b'\\', 'Ø'), (b']', 'Å'), (b'^', 'Ü'), (b'`', 'ä'),
            (b'{', 'æ'), (b'|', 'ø'), (b'}', 'å'), (b'~', 'ü'),
        ],
        Nrc::Portuguese => &[
            (b'[', 'Ã'), (b'\\', 'Ç'), (b']', 'Õ'), (b'{', 'ã'), (b'|', 'ç'), (b'}', 'õ'),
        ],
        Nrc::Spanish => &[
            (b'#', '£'), (b'@', '§'), (b'[', '¡'), (b'\\', 'Ñ'), (b']', '¿'),
            (b'{', '°'), (b'|', 'ñ'), (b'}', 'ç'),
        ],
        Nrc::Swedish => &[
            (b'@', 'É'), (b'[', 'Ä'), (b'\\', 'Ö'), (b']', 'Å'), (b'^', 'Ü'), (b'`', 'é'),
            (b'{', 'ä'), (b'|', 'ö'), (b'}', 'å'), (b'~', 'ü'),
        ],
        Nrc::Swiss => &[
            (b'#', 'ù'), (b'@', 'à'), (b'[', 'é'), (b'\\', 'ç'), (b']', 'ê'), (b'^', 'î'),
            (b'_', 'è'), (b'`', 'ô'), (b'{', 'ä'), (b'|', 'ö'), (b'}', 'ü'), (b'~', 'û'),
        ],
        Nrc::Hebrew => {
            // DEC 7-bit Hebrew: 0x60..=0x7A are the 27 letters alef..tav. TODO(verify)
            if (0x60..=0x7A).contains(&code) {
                return char::from_u32(0x5D0 + u32::from(code - 0x60)).unwrap_or(UNDEFINED);
            }
            &[]
        }
    };
    table.iter().find(|(c, _)| *c == code).map_or(char::from(code), |&(_, g)| g)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn special_graphics_line_drawing() {
        assert_eq!(Charset::DecSpecial.map(b'q'), '─');
        assert_eq!(Charset::DecSpecial.map(b'x'), '│');
        assert_eq!(Charset::DecSpecial.map(b'l'), '┌');
        assert_eq!(Charset::DecSpecial.map(b'A'), 'A');
    }

    #[test]
    fn supplemental_differs_from_latin1() {
        assert_eq!(Charset::DecSupplemental.map(0xD7), 'Œ');
        assert_eq!(Charset::Latin1.map(0xD7), '×');
        assert_eq!(Charset::DecSupplemental.map(0xE9), 'é');
    }

    #[test]
    fn uk_pound() {
        assert_eq!(Charset::Uk.map(b'#'), '£');
        assert_eq!(Charset::Ascii.map(b'#'), '#');
    }

    #[test]
    fn nrcs_replace_only_their_positions() {
        assert_eq!(Charset::Nrcs(Nrc::German).map(b'['), 'Ä');
        assert_eq!(Charset::Nrcs(Nrc::German).map(b'~'), 'ß');
        assert_eq!(Charset::Nrcs(Nrc::German).map(b'A'), 'A');
        assert_eq!(Charset::Nrcs(Nrc::Swiss).map(b'_'), 'è');
        assert_eq!(Charset::Nrcs(Nrc::French).map(b'#'), '£');
    }

    #[test]
    fn iso_sets() {
        assert_eq!(Charset::Latin2.map(0xA1), 'Ą');
        assert_eq!(Charset::Latin2.map(0xFF), '˙');
        assert_eq!(Charset::Latin5.map(0xDD), 'İ');
        assert_eq!(Charset::LatinCyrillic.map(0xB0), 'А');
        assert_eq!(Charset::LatinCyrillic.map(0xFF), 'џ');
        assert_eq!(Charset::IsoGreek.map(0xC1), 'Α');
        assert_eq!(Charset::IsoGreek.map(0xFE), 'ώ');
        assert_eq!(Charset::IsoHebrew.map(0xE0), 'א');
        assert_eq!(Charset::IsoHebrew.map(0xFA), 'ת');
        // Through GL a 96-set is addressed by columns 2-7.
        assert_eq!(Charset::Latin2.map(0x21), 'Ą');
    }

    #[test]
    fn drcs_code_points_round_trip() {
        let ch = Charset::Drcs(3).map(b'A');
        assert_eq!(drcs_decode(ch), Some((3, 0x21)));
        assert_eq!(drcs_decode('A'), None);
    }
}
