//! The window loop for machines with no graphics hardware.
//!
//! eframe draws through the GPU. Where there is none (a virtual machine, a remote desktop session) Windows
//! stands in a software adapter, and every frame is then rasterized by the CPU, across every core, for the
//! whole window, however little changed. A typed character cost as much as a repaint of the screen, and the time
//! between a key and its echo was dominated by that.
//!
//! This loop keeps what has been drawn instead. The CPU renderer (`vt520-softrender`) caches each primitive egui
//! produces and redraws only those that changed, and the window is updated with just the rectangles that
//! changed, as GDI does for a program like PuTTY. The rest is the same as eframe's: winit for the window,
//! egui-winit for the input and the platform's side of egui's output, and the same [`App`].

use crate::app::App;
use eframe::egui::{self, ViewportId};
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vt520_softrender::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

type Error = Box<dyn std::error::Error + Send + Sync>;

/// What other threads can tell the loop.
enum Wake {
    /// A repaint is wanted at this time (now, if it has passed).
    Repaint(Instant),
}

struct SoftApp {
    ctx: egui::Context,
    viewport: Option<egui::ViewportBuilder>,
    app: App,
    window: Option<Arc<Window>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    egui_state: Option<egui_winit::State>,
    renderer: EguiSoftwareRender,
    /// When the next frame is due even if nothing wakes the loop (the blink, an animation).
    next_repaint: Option<Instant>,
    /// What the last frame took to prepare, draw and present, in seconds.
    last_cost: Option<f32>,
    failed: Option<Error>,
}

/// Run the app in its own window, drawn by the CPU. Returns when the window is closed.
pub fn run(launch_profile: Option<String>, viewport: egui::ViewportBuilder) -> Result<(), Error> {
    let mut builder = EventLoop::<Wake>::with_user_event();
    // Num Lock, the keypad's top row and Alt+F3..F10 never reach egui; take them from the message loop.
    #[cfg(windows)]
    crate::winkeys::install(&mut builder);
    let event_loop = builder.build()?;

    let ctx = egui::Context::default();
    // Other threads (the host's data arriving, a finished lookup) ask for frames through the context.
    let proxy = Mutex::new(event_loop.create_proxy());
    ctx.set_request_repaint_callback(move |info| {
        if let Ok(p) = proxy.lock() {
            let _ = p.send_event(Wake::Repaint(Instant::now() + info.delay));
        }
    });
    let app = App::new(&ctx, "the CPU, drawing only what changed (the software renderer)".to_string(), launch_profile);
    let mut soft = SoftApp {
        ctx,
        viewport: Some(viewport),
        app,
        window: None,
        surface: None,
        egui_state: None,
        renderer: EguiSoftwareRender::new(ColorFieldOrder::Bgra),
        next_repaint: None,
        last_cost: None,
        failed: None,
    };
    event_loop.run_app(&mut soft)?;
    soft.app.shutdown();
    soft.failed.map_or(Ok(()), Err)
}

impl SoftApp {
    fn open_window(&mut self, el: &ActiveEventLoop) -> Result<(), Error> {
        let viewport = self.viewport.take().unwrap_or_default();
        let attributes = egui_winit::create_winit_window_attributes(&self.ctx, viewport);
        let window = Arc::new(el.create_window(attributes)?);
        let context = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
        self.surface = Some(softbuffer::Surface::new(&context, window.clone()).map_err(|e| e.to_string())?);
        self.egui_state = Some(egui_winit::State::new(
            self.ctx.clone(),
            ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            None,
        ));
        window.request_redraw();
        window.focus_window();
        self.window = Some(window);
        Ok(())
    }

    /// Draw a frame: run the app, then update the window with what changed.
    fn redraw(&mut self, el: &ActiveEventLoop) -> Result<(), Error> {
        let (Some(window), Some(state), Some(surface)) = (self.window.clone(), self.egui_state.as_mut(), self.surface.as_mut()) else {
            return Ok(());
        };
        let size = window.inner_size();
        let (Some(width), Some(height)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return Ok(()); // minimized
        };
        let started = Instant::now();

        let raw_input = state.take_egui_input(&window);
        let close_requested = raw_input.viewport().close_requested();
        let cost = self.last_cost;
        let app = &mut self.app;
        let mut output = self.ctx.run_ui(raw_input, |ui| app.run_frame(ui, cost));
        state.handle_platform_output(&window, std::mem::take(&mut output.platform_output));

        let mut repaint_delay = Duration::MAX;
        if let Some(viewport_output) = output.viewport_output.remove(&ViewportId::ROOT) {
            repaint_delay = viewport_output.repaint_delay;
            let cancel = viewport_output.commands.contains(&egui::ViewportCommand::CancelClose);
            let mut actions = Vec::new();
            let info = state.egui_input_mut().viewports.entry(ViewportId::ROOT).or_default();
            egui_winit::process_viewport_commands(&self.ctx, info, viewport_output.commands, &window, &mut actions);
            for action in actions {
                match action {
                    egui_winit::ActionRequested::Paste => {
                        if let Some(text) = state.clipboard_text() {
                            state.egui_input_mut().events.push(egui::Event::Paste(text.replace("\r\n", "\n")));
                        }
                    }
                    egui_winit::ActionRequested::Copy => state.egui_input_mut().events.push(egui::Event::Copy),
                    egui_winit::ActionRequested::Cut => state.egui_input_mut().events.push(egui::Event::Cut),
                    _ => {}
                }
            }
            if close_requested && !cancel {
                el.exit();
            }
        }

        // Only what changed is drawn, and only that is handed to the window.
        let background = {
            let c = self.ctx.global_style().visuals.panel_fill;
            [c.b(), c.g(), c.r(), 255]
        };
        let primitives = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        surface.resize(width, height).map_err(|e| e.to_string())?;
        self.renderer.render_to_canvas(size.width as usize, size.height as usize, &primitives, &output.textures_delta, output.pixels_per_point);
        output.textures_delta.clear(); // applied, and egui would complain if it were dropped with deltas in it
        let mut buffer = surface.buffer_mut().map_err(|e| e.to_string())?;
        // A buffer that was not kept from the last frame has to be drawn in full.
        let rects = if buffer.age() == 0 { vec![[0, 0, size.width as usize, size.height as usize]] } else { self.renderer.dirty_rects() };
        if !rects.is_empty() {
            let pixels: &mut [[u8; 4]] = bytemuck::cast_slice_mut(&mut buffer);
            self.renderer.blit_rects(&mut BufferMutRef::new(pixels, size.width as usize, size.height as usize), &rects, background);
            let damage: Vec<softbuffer::Rect> = rects
                .iter()
                .filter_map(|&[x, y, w, h]| {
                    Some(softbuffer::Rect { x: x as u32, y: y as u32, width: NonZeroU32::new(w as u32)?, height: NonZeroU32::new(h as u32)? })
                })
                .collect();
            buffer.present_with_damage(&damage).map_err(|e| e.to_string())?;
        }

        self.last_cost = Some(started.elapsed().as_secs_f32());
        if repaint_delay.is_zero() {
            window.request_redraw();
        } else if repaint_delay != Duration::MAX {
            self.next_repaint = Some(Instant::now() + repaint_delay);
        }
        Ok(())
    }

    fn fail(&mut self, el: &ActiveEventLoop, error: Error) {
        self.failed = Some(error);
        el.exit();
    }
}

impl ApplicationHandler<Wake> for SoftApp {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_none() {
            if let Err(e) = self.open_window(el) {
                self.fail(el, e);
            }
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, event: Wake) {
        let Wake::Repaint(at) = event;
        if at <= Instant::now() {
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        } else {
            self.next_repaint = Some(self.next_repaint.map_or(at, |t| t.min(at)));
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let (Some(window), Some(state)) = (self.window.clone(), self.egui_state.as_mut()) else { return };
        match event {
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.redraw(el) {
                    self.fail(el, e);
                }
            }
            WindowEvent::CloseRequested => {
                // The app is told, and may ask for the window to stay (unsaved connections to confirm).
                state.egui_input_mut().viewports.entry(ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
                window.request_redraw();
            }
            event => {
                if state.on_window_event(&window, &event).repaint {
                    window.request_redraw();
                }
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        match self.next_repaint {
            Some(at) if at <= Instant::now() => {
                self.next_repaint = None;
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
                el.set_control_flow(ControlFlow::Wait);
            }
            Some(at) => el.set_control_flow(ControlFlow::WaitUntil(at)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}
