//! What the app remembers between runs that is not a setting: where the window was and which profile
//! was used last. Kept in `state.json` next to the other files, written when the app closes (and the
//! last profile as soon as it is used, in case the app does not get to close properly).

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Where the window was. Positions and sizes are in egui points (the unit the window is created
/// in); `scale` is how many screen pixels a point was, which is needed to compare them with the
/// screen.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    /// Top left of the window, outer edge (title bar included).
    pub x: f32,
    pub y: f32,
    /// Size inside the frame.
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    /// The window was maximised. `x`, `y`, `width` and `height` then still hold where it was before,
    /// which is what un-maximising returns to.
    pub maximized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        WindowState { x: 0.0, y: 0.0, width: 830.0, height: 580.0, scale: 1.0, maximized: false }
    }
}

/// The screen area in pixels, `(left, top, width, height)`: all monitors together.
pub type ScreenBounds = (i32, i32, i32, i32);

impl WindowState {
    /// Worth using: a size nobody would have chosen (from a damaged or edited file) is not.
    pub fn is_sane(&self) -> bool {
        let ok = |v: f32, min: f32, max: f32| v.is_finite() && (min..=max).contains(&v);
        ok(self.width, 200.0, 20_000.0)
            && ok(self.height, 100.0, 20_000.0)
            && ok(self.x, -30_000.0, 30_000.0)
            && ok(self.y, -30_000.0, 30_000.0)
            && ok(self.scale, 0.25, 8.0)
    }

    /// This window moved (and made smaller if it has to be) so that all of it is on the screen.
    /// Screens change between runs: a monitor is unplugged, a remote session has another resolution
    /// or scaling. The position was saved with `self.scale`; `current_scale` is what the screen uses
    /// now (the size is kept in points, so the window looks the same size). With no screen
    /// information the window is left as it was.
    pub fn fitted(&self, screen: Option<ScreenBounds>, current_scale: Option<f32>) -> WindowState {
        let Some((sx, sy, sw, sh)) = screen else { return *self };
        let scale = current_scale.filter(|s| (0.25..=8.0).contains(s)).unwrap_or(self.scale);
        // What the frame adds around the window's contents, in pixels (generous: title bar and borders).
        let (frame_w, frame_h) = (16, 48);
        let width = ((self.width * scale) as i32).min(sw - frame_w).max(1);
        let height = ((self.height * scale) as i32).min(sh - frame_h).max(1);
        // The nearest place where all of the window is on the screen, which is where it already is
        // if it was.
        let left = ((self.x * self.scale) as i32).clamp(sx, (sx + sw - width - frame_w).max(sx));
        let top = ((self.y * self.scale) as i32).clamp(sy, (sy + sh - height - frame_h).max(sy));
        WindowState {
            x: left as f32 / scale,
            y: top as f32 / scale,
            width: width as f32 / scale,
            height: height as f32 / scale,
            scale,
            maximized: self.maximized,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub window: Option<WindowState>,
    /// The id of the profile a connection was last started from.
    pub last_profile: Option<u64>,
    /// The profiles connections were started from, the most recent first, for the Windows taskbar's
    /// Jump List (see [`State::push_recent`]).
    pub recent_profiles: Vec<u64>,
    /// A default WSL profile has been dealt with (added, or not wanted because there was one): it is not
    /// added again if it is deleted.
    pub wsl_profile_done: bool,
    /// The user's choice of light (`true`) or dark (`false`) mode; none until they make one, which
    /// leaves the app following the system.
    pub light_mode: Option<bool>,
    /// How far the whole window is zoomed (Ctrl and + or -, or the buttons in the tab strip); none until the user
    /// changes it, which leaves it at normal size.
    pub zoom: Option<f32>,
    /// A launch while the app is running opens in a tab of that window instead of a new window (on by default). Applies
    /// from the next start, and is read before the window exists, so it lives here and not in Preferences.
    pub single_instance: bool,
    /// Start with the Profiles list showing (on by default). Off, the window starts on the terminal view, which is
    /// empty until a connection is opened (the Profiles tab is still there).
    pub show_profile_list: bool,
}

impl Default for State {
    fn default() -> Self {
        State { window: None, last_profile: None, recent_profiles: Vec::new(), wsl_profile_done: false, light_mode: None, zoom: None, single_instance: true, show_profile_list: true }
    }
}

/// Zoom levels worth using: a saved one outside this (from a damaged or edited file) is ignored.
pub const ZOOM_RANGE: std::ops::RangeInclusive<f32> = 0.5..=4.0;

/// How many recent profiles are kept.
pub const MAX_RECENT_PROFILES: usize = 10;

impl State {
    /// Note that a connection was started from profile `id`: it goes to the front of the recent
    /// profiles, wherever it was before, and the oldest fall off the end.
    pub fn push_recent(&mut self, id: u64) {
        self.recent_profiles.retain(|&r| r != id);
        self.recent_profiles.insert(0, id);
        self.recent_profiles.truncate(MAX_RECENT_PROFILES);
    }

    /// The saved zoom, if it is one to use.
    pub fn saved_zoom(&self) -> Option<f32> {
        self.zoom.filter(|z| z.is_finite() && ZOOM_RANGE.contains(z))
    }

    /// What was saved, or nothing if there is no file or it cannot be read.
    pub fn load(path: &Path) -> State {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self).unwrap_or_default())
    }
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn GetSystemMetrics(index: i32) -> i32;
    fn SetProcessDpiAwarenessContext(context: isize) -> i32;
    fn GetDpiForSystem() -> u32;
}

/// Without this the system answers in scaled-down units, not the pixels the window is placed in.
/// The window library asks for the same thing when it starts, which then changes nothing.
#[cfg(windows)]
fn dpi_aware() {
    const PER_MONITOR_AWARE_V2: isize = -4;
    // SAFETY: takes a constant, and failing (already set) is harmless.
    unsafe {
        SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2);
    }
}

/// The area covered by all monitors, in pixels.
#[cfg(windows)]
pub fn screen_bounds() -> Option<ScreenBounds> {
    const SM_XVIRTUALSCREEN: i32 = 76;
    const SM_YVIRTUALSCREEN: i32 = 77;
    const SM_CXVIRTUALSCREEN: i32 = 78;
    const SM_CYVIRTUALSCREEN: i32 = 79;
    dpi_aware();
    // SAFETY: GetSystemMetrics takes a number and returns a number.
    let (x, y, w, h) = unsafe {
        (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN))
    };
    (w > 0 && h > 0).then_some((x, y, w, h))
}

/// How many pixels a point is on the screen now (the scaling setting: 1.5 for 150%).
#[cfg(windows)]
pub fn screen_scale() -> Option<f32> {
    dpi_aware();
    // SAFETY: returns a number.
    let dpi = unsafe { GetDpiForSystem() };
    (dpi > 0).then_some(dpi as f32 / 96.0)
}

/// Other systems place a window that has strayed off the screen themselves.
#[cfg(not(windows))]
pub fn screen_bounds() -> Option<ScreenBounds> {
    None
}

#[cfg(not(windows))]
pub fn screen_scale() -> Option<f32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(x: f32, y: f32, width: f32, height: f32, scale: f32) -> WindowState {
        WindowState { x, y, width, height, scale, maximized: false }
    }

    /// Where a fitted window ends up, as (x, y, width, height).
    fn placed(w: WindowState) -> (f32, f32, f32, f32) {
        (w.x, w.y, w.width, w.height)
    }

    #[test]
    fn a_window_that_is_on_the_screen_stays_where_it_was() {
        let screen = Some((0, 0, 1920, 1080));
        let w = window(100.0, 100.0, 830.0, 580.0, 1.0);
        assert_eq!(placed(w.fitted(screen, Some(1.0))), placed(w));
        assert_eq!(placed(w.fitted(None, None)), placed(w), "no screen information: left alone");
    }

    #[test]
    fn a_window_that_is_partly_or_wholly_off_the_screen_is_moved_onto_it() {
        let screen = Some((0, 0, 1920, 1080));
        // Hanging off the right and bottom edges: pulled back so all of it shows.
        let (x, y, w, h) = placed(window(1800.0, 900.0, 830.0, 580.0, 1.0).fitted(screen, Some(1.0)));
        assert!(x >= 0.0 && x + w + 16.0 <= 1920.0 && y >= 0.0 && y + h + 48.0 <= 1080.0, "{x} {y} {w} {h}");
        assert_eq!((w, h), (830.0, 580.0), "moved, not resized");
        // On a monitor that is gone.
        let (x, ..) = placed(window(2500.0, 100.0, 830.0, 580.0, 1.0).fitted(screen, Some(1.0)));
        assert!(x + 830.0 + 16.0 <= 1920.0 && x >= 0.0);
        // Above and to the left.
        let (x, y, ..) = placed(window(-400.0, -300.0, 830.0, 580.0, 1.0).fitted(screen, Some(1.0)));
        assert_eq!((x, y), (0.0, 0.0));
    }

    #[test]
    fn a_window_bigger_than_the_screen_is_made_to_fit() {
        // Saved on a big screen, now on a small one (a remote session, say).
        let (x, y, w, h) = placed(window(50.0, 50.0, 1800.0, 1000.0, 1.0).fitted(Some((0, 0, 1024, 768)), Some(1.0)));
        assert!(x >= 0.0 && y >= 0.0 && x + w + 16.0 <= 1024.0 && y + h + 48.0 <= 768.0, "{x} {y} {w} {h}");
    }

    #[test]
    fn monitors_to_the_left_and_scaling_are_understood() {
        // A second monitor to the left of the main one: the screen starts at a negative x.
        let screen = Some((-1920, 0, 3840, 1080));
        let w = window(-1500.0, 100.0, 830.0, 580.0, 1.0);
        assert_eq!(placed(w.fitted(screen, Some(1.0))), placed(w), "on the left monitor, so it stays");
        let (x, ..) = placed(window(-3000.0, 100.0, 830.0, 580.0, 1.0).fitted(screen, Some(1.0)));
        assert!(x >= -1920.0, "the gone monitor's place is brought back");
        // The scaling went from 100% to 150%: the size in points is kept, the pixels grow, and it still fits.
        let screen = Some((0, 0, 1920, 1080));
        let fitted = window(1000.0, 400.0, 830.0, 580.0, 1.0).fitted(screen, Some(1.5));
        assert_eq!(fitted.scale, 1.5);
        assert_eq!((fitted.width, fitted.height), (830.0, 580.0));
        assert!((fitted.x + fitted.width) * 1.5 + 16.0 <= 1920.0 && (fitted.y + fitted.height) * 1.5 + 48.0 <= 1080.0);
    }

    #[test]
    fn silly_sizes_are_not_sane() {
        assert!(WindowState::default().is_sane());
        assert!(!window(0.0, 0.0, 5.0, 580.0, 1.0).is_sane());
        assert!(!window(0.0, 0.0, 830.0, 580.0, 0.0).is_sane());
        assert!(!window(f32::NAN, 0.0, 830.0, 580.0, 1.0).is_sane());
        assert!(!window(90_000.0, 0.0, 830.0, 580.0, 1.0).is_sane());
    }

    #[test]
    fn recent_profiles_are_most_recent_first_without_repeats() {
        let mut s = State::default();
        for id in [1, 2, 3, 2] {
            s.push_recent(id);
        }
        assert_eq!(s.recent_profiles, vec![2, 3, 1]);
        for id in 10..30 {
            s.push_recent(id);
        }
        assert_eq!(s.recent_profiles.len(), MAX_RECENT_PROFILES);
        assert_eq!(s.recent_profiles[0], 29);
        assert_eq!(State::load(Path::new("no-such-file.json")).recent_profiles, Vec::<u64>::new());
    }

    #[test]
    fn state_is_saved_and_bad_files_give_nothing() {
        let dir = std::env::temp_dir().join(format!("vt520-state-{}", std::process::id()));
        let path = dir.join("state.json");
        assert_eq!(State::load(&path), State::default());
        let state = State {
            window: Some(WindowState { x: 40.0, y: 60.0, width: 900.0, height: 640.0, scale: 1.25, maximized: true }),
            last_profile: Some(7),
            recent_profiles: vec![7, 2],
            wsl_profile_done: true,
            light_mode: Some(true),
            zoom: Some(1.25),
            single_instance: false,
            show_profile_list: false,
        };
        state.save(&path).unwrap();
        assert_eq!(State::load(&path), state);
        assert_eq!(state.saved_zoom(), Some(1.25));
        for bad in [0.0, -1.0, 0.1, 40.0, f32::NAN] {
            assert_eq!(State { zoom: Some(bad), ..State::default() }.saved_zoom(), None, "{bad}");
        }
        assert_eq!(State::default().saved_zoom(), None);
        assert!(State::default().show_profile_list && State::default().single_instance, "both are on until turned off");
        std::fs::write(&path, r#"{"last_profile": 3}"#).unwrap();
        assert_eq!(State::load(&path), State { window: None, last_profile: Some(3), ..State::default() }, "missing parts are just missing");
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(State::load(&path), State::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
