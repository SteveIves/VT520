//! Fitting the terminal to its window. Everything here works in physical pixels.

use crate::prefs::{MAX_FONT_HEIGHT, MIN_FONT_HEIGHT};

/// Cell size (w, h) for the built-in font so that `cols` x `rows` fill the space, keeping the
/// 1:2 cell shape of the VT520's 10x20 cell.
pub fn fit_builtin_cell(avail_w: f32, avail_h: f32, cols: usize, rows: usize) -> (usize, usize) {
    let by_height = avail_h / rows.max(1) as f32;
    let by_width = 2.0 * avail_w / cols.max(1) as f32;
    builtin_cell(by_height.min(by_width).floor() as usize)
}

/// Physical pixels for a size given at 100% display scaling (`pixels_per_point` is 1.0 there).
pub fn physical(size: usize, pixels_per_point: f32) -> usize {
    ((size as f32 * pixels_per_point.max(0.25)).round() as usize).max(1)
}

/// The built-in font's cell for a height in physical pixels. The upper limit leaves room for the
/// largest preference at high display scaling.
pub fn builtin_cell(height: usize) -> (usize, usize) {
    let h = height.clamp(MIN_FONT_HEIGHT, MAX_FONT_HEIGHT * 4);
    (((h as f32) / 2.0).round() as usize, h)
}

/// Whole-pixel magnification of a fixed-size bitmap font that fits `cols` x `rows` in the space.
pub fn fit_int_scale(avail_w: f32, avail_h: f32, cell: (usize, usize), cols: usize, rows: usize) -> usize {
    let w = avail_w / (cols.max(1) * cell.0.max(1)) as f32;
    let h = avail_h / (rows.max(1) * cell.1.max(1)) as f32;
    (w.min(h).floor() as usize).max(1)
}

/// Columns and rows that fit in the space at a given cell size.
pub fn grid_for_window(avail_w: f32, avail_h: f32, cell: (usize, usize)) -> (usize, usize) {
    let cols = (avail_w / cell.0.max(1) as f32).floor().max(0.0) as usize;
    let rows = (avail_h / cell.1.max(1) as f32).floor().max(0.0) as usize;
    (cols, rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_cell_fills_the_limiting_dimension() {
        // 80x24 in 800x480: the VT520's 10x20 cell exactly.
        assert_eq!(fit_builtin_cell(800.0, 480.0, 80, 24), (10, 20));
        // Wider window: height limits.
        assert_eq!(fit_builtin_cell(2000.0, 480.0, 80, 24), (10, 20));
        // Narrow window: width limits (80 columns of 8px => 16px tall cells).
        assert_eq!(fit_builtin_cell(640.0, 1000.0, 80, 24), (8, 16));
        // Absurdly small windows still give a readable minimum.
        assert_eq!(fit_builtin_cell(10.0, 10.0, 80, 24), (4, 8));
    }

    #[test]
    fn sizes_follow_display_scaling() {
        assert_eq!(physical(20, 1.0), 20);
        assert_eq!(physical(20, 1.5), 30);
        assert_eq!(physical(20, 2.0), 40);
        assert_eq!(physical(20, 3.0), 60);
        assert_eq!(builtin_cell(physical(20, 2.0)), (20, 40));
        assert_eq!(builtin_cell(physical(MAX_FONT_HEIGHT, 3.0)), (96, 192));
    }

    #[test]
    fn integer_scale_never_drops_below_one() {
        assert_eq!(fit_int_scale(1600.0, 960.0, (10, 20), 80, 24), 2);
        assert_eq!(fit_int_scale(700.0, 400.0, (10, 20), 80, 24), 1);
    }

    #[test]
    fn grid_follows_window() {
        assert_eq!(grid_for_window(1000.0, 500.0, (10, 20)), (100, 25));
        assert_eq!(grid_for_window(5.0, 5.0, (10, 20)), (0, 0));
    }
}
