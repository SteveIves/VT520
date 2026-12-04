//! The colours hosts can ask for with SGR: the 16 named colours, the xterm 6x6x6 cube and grey ramp
//! of the 256-colour palette, and true colour. The VT520 itself is monochrome, so none of this comes
//! from the manual; the 16 colours are the Windows Terminal "Campbell" set and the rest is xterm's.

use eframe::egui::Color32;
use vt520_core::screen::Color;

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// Colours 0-15 for text on a dark screen, and for every background.
pub const STANDARD: [Color32; 16] = [
    rgb(12, 12, 12),
    rgb(197, 15, 31),
    rgb(19, 161, 14),
    rgb(193, 156, 0),
    rgb(30, 80, 235),
    rgb(170, 50, 185),
    rgb(58, 150, 221),
    rgb(204, 204, 204),
    rgb(118, 118, 118),
    rgb(231, 72, 86),
    rgb(22, 198, 12),
    rgb(249, 241, 165),
    rgb(59, 120, 255),
    rgb(180, 0, 158),
    rgb(97, 214, 214),
    rgb(242, 242, 242),
];

/// Colours 0-15 for text on the pale light-mode screen. Bright white and yellow would vanish there, so
/// every entry is dark enough to read on all three pale screens (white, green and amber).
pub const ON_LIGHT: [Color32; 16] = [
    rgb(0, 0, 0),
    rgb(170, 0, 0),
    rgb(0, 110, 0),
    rgb(125, 85, 0),
    rgb(0, 0, 170),
    rgb(140, 0, 140),
    rgb(0, 100, 115),
    rgb(95, 95, 95),
    rgb(64, 64, 64),
    rgb(190, 25, 25),
    rgb(0, 120, 35),
    rgb(140, 95, 0),
    rgb(25, 55, 210),
    rgb(160, 25, 160),
    rgb(0, 115, 130),
    rgb(50, 50, 50),
];

/// The colour of palette entry `n`. Entries 0-15 come from `ON_LIGHT` when `on_light`, else `STANDARD`.
pub fn indexed(n: u8, on_light: bool) -> Color32 {
    match n {
        0..=15 => {
            if on_light {
                ON_LIGHT[usize::from(n)]
            } else {
                STANDARD[usize::from(n)]
            }
        }
        16..=231 => {
            const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
            let i = usize::from(n - 16);
            rgb(LEVELS[i / 36], LEVELS[(i / 6) % 6], LEVELS[i % 6])
        }
        232..=255 => {
            let v = 8 + 10 * (n - 232);
            rgb(v, v, v)
        }
    }
}

/// Resolve a cell colour: `None` for `Color::Default`, which the caller fills in from the screen scheme.
/// With `bright`, the standard colours 0-7 become their bright forms (bold text shown as bright).
pub fn resolve(c: Color, bright: bool, on_light: bool) -> Option<Color32> {
    match c {
        Color::Default => None,
        Color::Indexed(n) => Some(indexed(if bright && n < 8 { n + 8 } else { n }, on_light)),
        Color::Rgb(r, g, b) => Some(rgb(r, g, b)),
    }
}

/// WCAG contrast ratio between two colours.
#[cfg(test)]
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let lum = |c: Color32| {
        let f = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
    };
    let (la, lb) = (lum(a), lum(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Colors;

    #[test]
    fn the_cube_and_grey_ramp_follow_xterm() {
        assert_eq!(indexed(16, false), rgb(0, 0, 0));
        assert_eq!(indexed(21, false), rgb(0, 0, 255));
        assert_eq!(indexed(196, false), rgb(255, 0, 0));
        assert_eq!(indexed(46, false), rgb(0, 255, 0));
        assert_eq!(indexed(145, false), rgb(175, 175, 175));
        assert_eq!(indexed(231, false), rgb(255, 255, 255));
        assert_eq!(indexed(232, false), rgb(8, 8, 8));
        assert_eq!(indexed(255, false), rgb(238, 238, 238));
        // Above 15 the palette is the same in light mode.
        assert_eq!(indexed(100, true), indexed(100, false));
    }

    #[test]
    fn bold_makes_the_standard_colours_bright_only() {
        assert_eq!(resolve(Color::Indexed(1), true, false), Some(STANDARD[9]));
        assert_eq!(resolve(Color::Indexed(1), false, false), Some(STANDARD[1]));
        assert_eq!(resolve(Color::Indexed(9), true, false), Some(STANDARD[9]));
        assert_eq!(resolve(Color::Indexed(100), true, false), Some(indexed(100, false)));
        assert_eq!(resolve(Color::Rgb(1, 2, 3), true, false), Some(rgb(1, 2, 3)));
        assert_eq!(resolve(Color::Default, true, false), None);
    }

    #[test]
    fn light_mode_colours_can_be_read_on_every_pale_screen() {
        for name in ["white", "green", "amber"] {
            let pale = Colors::by_name(name, true).background;
            for (i, &c) in ON_LIGHT.iter().enumerate() {
                let ratio = contrast(c, pale);
                assert!(ratio >= 4.5, "{name}: colour {i} has contrast {ratio:.2} on the pale screen");
            }
        }
    }

    #[test]
    fn dark_mode_colours_can_be_read_on_black_apart_from_black_itself() {
        for (i, &c) in STANDARD.iter().enumerate().skip(1) {
            let ratio = contrast(c, Color32::BLACK);
            assert!(ratio >= 3.0, "colour {i} has contrast {ratio:.2} on black");
        }
    }
}
