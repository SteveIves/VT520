//! Waking the window from other threads.
//!
//! The window only draws a frame when something asks for one. Threads that have news for it (bytes
//! arriving from the host, a background lookup that has finished) call [`wake`], so the news is on screen
//! at once instead of waiting for the next timed repaint. Without this, every character echoed by the
//! host would sit in a queue until the window next happened to look, and the only way to keep that short
//! was to redraw the whole window many times a second even when nothing was happening.

use eframe::egui;
use std::sync::OnceLock;

static CTX: OnceLock<egui::Context> = OnceLock::new();

/// Remember the window's context. Called once, as the app starts.
pub fn set(ctx: egui::Context) {
    let _ = CTX.set(ctx);
}

/// Ask for a frame. Cheap, and safe from any thread; does nothing before [`set`] (and in tests).
pub fn wake() {
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}
