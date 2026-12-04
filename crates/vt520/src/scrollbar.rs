//! The scroll bar beside a terminal screen: where its thumb is, and what a click or drag on it means.
//!
//! The track stands for the scroll-back and the screen together. The thumb is the screen-sized
//! window onto them, at the bottom when the view shows the screen.

/// Width in points of the strip the bar occupies.
pub const WIDTH: f32 = 14.0;

const MIN_THUMB: f32 = 24.0;

/// The thumb's top and height, in points down the track, for a screen of `rows` lines, `history`
/// lines of scroll-back and a view scrolled back by `offset`.
pub fn thumb(track: f32, rows: usize, history: usize, offset: usize) -> (f32, f32) {
    if history == 0 {
        return (0.0, track);
    }
    let total = (rows + history) as f32;
    let height = (track * rows as f32 / total).max(MIN_THUMB).min(track);
    let fraction = (history - offset.min(history)) as f32 / history as f32;
    (fraction * (track - height), height)
}

/// How far back to scroll when the pointer is `y` points down the track, so that the thumb's middle
/// is under it.
pub fn offset_for(y: f32, track: f32, rows: usize, history: usize) -> usize {
    if history == 0 {
        return 0;
    }
    let (_, height) = thumb(track, rows, history, 0);
    let room = (track - height).max(1.0);
    let fraction = ((y - height / 2.0) / room).clamp(0.0, 1.0);
    ((1.0 - fraction) * history as f32).round() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_history_the_thumb_fills_the_track() {
        assert_eq!(thumb(300.0, 24, 0, 0), (0.0, 300.0));
        assert_eq!(offset_for(100.0, 300.0, 24, 0), 0);
    }

    #[test]
    fn the_thumb_is_at_the_bottom_on_the_screen_and_at_the_top_at_the_oldest_line() {
        let (top, h) = thumb(300.0, 25, 75, 0);
        assert_eq!(h, 75.0, "a quarter of the track: the screen is a quarter of everything");
        assert_eq!(top + h, 300.0);
        let (top, h) = thumb(300.0, 25, 75, 75);
        assert_eq!((top, h), (0.0, 75.0));
        let (top, _) = thumb(300.0, 25, 75, 30);
        assert!(top > 0.0 && top < 225.0);
    }

    #[test]
    fn a_long_history_keeps_a_thumb_big_enough_to_grab() {
        assert_eq!(thumb(300.0, 25, 100_000, 0).1, MIN_THUMB);
    }

    #[test]
    fn dragging_to_the_ends_gives_the_ends_of_the_scroll_back() {
        assert_eq!(offset_for(0.0, 300.0, 25, 75), 75);
        assert_eq!(offset_for(300.0, 300.0, 25, 75), 0);
        assert_eq!(offset_for(-50.0, 300.0, 25, 75), 75);
        let mid = offset_for(150.0, 300.0, 25, 75);
        assert!(mid > 20 && mid < 55, "{mid}");
    }

    #[test]
    fn the_thumb_follows_the_offset_it_would_give() {
        for off in [0, 10, 40, 75] {
            let (top, h) = thumb(300.0, 25, 75, off);
            assert_eq!(offset_for(top + h / 2.0, 300.0, 25, 75), off);
        }
    }
}
