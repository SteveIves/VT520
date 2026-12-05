// A graphical program, not a console one: started from PowerShell or cmd.exe it returns the prompt at
// once instead of making the shell wait until the window is closed.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod dialog;
mod filepick;
mod font;
mod input;
mod jumplist;
mod keytap;
mod layout;
mod palette;
mod prefs;
mod profiles;
mod render;
mod scrollbar;
mod secrets;
mod selection;
mod session;
mod settings_ui;
mod single_instance;
mod softwin;
mod ssh;
mod ssh_config;
mod state;
mod tabs;
mod telnet;
mod transport;
mod wake;
mod winkeys;
mod wsl;

/// The version shown to the user: major and minor from the workspace `Cargo.toml`, and the build
/// number counted by `build.rs`.
pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR"), ".", env!("VT520_BUILD"));

/// A program with no console of its own has nowhere to print. When it was started from a shell, borrow
/// that shell's console so `--version` and panic messages still show. Output that has been redirected
/// (to a file or a pipe) is left alone.
#[cfg(windows)]
fn use_parent_console() {
    use std::ffi::c_void;
    use std::os::windows::io::IntoRawHandle;
    unsafe extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
        fn GetStdHandle(which: u32) -> *mut c_void;
        fn SetStdHandle(which: u32, handle: *mut c_void) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const STD_ERROR_HANDLE: u32 = -12i32 as u32;
    let unset = |h: *mut c_void| h.is_null() || h as isize == -1;
    // SAFETY: plain Win32 calls with valid arguments; the handle given to SetStdHandle is kept open.
    unsafe {
        if unset(GetStdHandle(STD_OUTPUT_HANDLE)) && AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
            if let Ok(console) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
                let handle = console.into_raw_handle();
                SetStdHandle(STD_OUTPUT_HANDLE, handle.cast());
                SetStdHandle(STD_ERROR_HANDLE, handle.cast());
            }
        }
    }
}

/// On Linux and macOS a program started from a shell keeps the shell waiting until it exits. Start
/// again as a background process of its own (a new session, no terminal) and let this copy exit, so
/// the prompt comes back at once. `--foreground` keeps the app attached to the shell instead, which
/// is handy for seeing its output. Nothing is done when the app was not started from a terminal
/// (a desktop launcher, say).
#[cfg(unix)]
fn detach_from_shell() {
    use std::io::{IsTerminal, stderr, stdin, stdout};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    if std::env::var_os("VT520_DETACHED").is_some() || std::env::args().any(|a| a == "--foreground") {
        return;
    }
    if !(stdin().is_terminal() || stdout().is_terminal() || stderr().is_terminal()) {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let mut child = Command::new(exe);
    child.args(std::env::args_os().skip(1)).env("VT520_DETACHED", "1").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and touches no memory of ours; it runs in the new process
    // between fork and exec.
    unsafe {
        child.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    // If the new process could not be started, carry on in this one.
    if child.spawn().is_ok() {
        std::process::exit(0);
    }
}

/// The profile asked for with `--profile <id or name>` (or `--profile=<id or name>`), which the app
/// connects as soon as it has started. The Windows taskbar's Jump List starts the app this way.
fn profile_argument(args: impl IntoIterator<Item = String>) -> Option<String> {
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        if a == "--profile" {
            return args.next();
        }
        if let Some(v) = a.strip_prefix("--profile=") {
            return Some(v.to_string());
        }
    }
    None
}

/// How frames reach the screen. eframe's own choice is vsync with two frames queued ahead, which suits an
/// animation and costs a terminal one or two refresh intervals on every typed character (more where
/// the frames are drawn by the CPU, as on a machine with no GPU). Here one frame at most is queued and
/// vsync is off, falling back to vsync where the system cannot do without it. Frames are only drawn when
/// there is something new to show, so nothing runs flat out while the window is idle. Set `VT520_VSYNC=1`
/// to go back to waiting for vsync.
fn present_config() -> eframe::SurfaceConfig {
    let vsync = std::env::var("VT520_VSYNC").is_ok_and(|v| !matches!(v.trim(), "" | "0"));
    eframe::SurfaceConfig {
        present_mode: if vsync { eframe::wgpu::PresentMode::AutoVsync } else { eframe::wgpu::PresentMode::AutoNoVsync },
        desired_maximum_frame_latency: Some(1),
    }
}

/// Draw with the graphics adapter whose name contains `wanted` (any case), as `VT520_ADAPTER` asks, instead of the one
/// the system prefers. Another adapter is used if none matches. The About view says which one is in use.
fn adapter_named(wanted: String) -> eframe::egui_wgpu::WgpuSetup {
    use eframe::egui_wgpu::{WgpuSetup, WgpuSetupCreateNew};
    let pick = std::sync::Arc::new(move |adapters: &[eframe::wgpu::Adapter], _: Option<&eframe::wgpu::Surface<'_>>| {
        adapters
            .iter()
            .find(|a| a.get_info().name.to_lowercase().contains(&wanted))
            .or_else(|| adapters.first())
            .cloned()
            .ok_or_else(|| "no graphics adapter found".to_string())
    });
    WgpuSetup::CreateNew(WgpuSetupCreateNew { native_adapter_selector: Some(pick), ..WgpuSetupCreateNew::without_display_handle() })
}

/// Whether to draw with the CPU renderer and its own window loop (`softwin.rs`) instead of eframe's GPU one.
/// `VT520_RENDERER=software` or `gpu` decides it; otherwise it is the CPU one when the system has no graphics adapter
/// but a software stand-in such as Microsoft Basic Render Driver, which is what a virtual machine has. (On other
/// systems than Windows it is only used when asked for.)
fn use_software_renderer() -> bool {
    match std::env::var("VT520_RENDERER").unwrap_or_default().trim().to_lowercase().as_str() {
        "software" | "cpu" => return true,
        "gpu" | "wgpu" => return false,
        _ => {}
    }
    if !cfg!(windows) {
        return false;
    }
    use eframe::wgpu;
    let backends = wgpu::Backends::PRIMARY;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_without_display_handle() });
    let adapters = pollster::block_on(instance.enumerate_adapters(backends));
    !adapters.is_empty() && adapters.iter().all(|a| a.get_info().device_type == wgpu::DeviceType::Cpu)
}

fn main() -> eframe::Result {
    #[cfg(windows)]
    use_parent_console();
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("VT520 {VERSION}");
        return Ok(());
    }
    #[cfg(unix)]
    detach_from_shell();
    // With the option on, a launch while the app is already running goes to that window instead.
    let launch_profile = profile_argument(std::env::args().skip(1));
    if state::State::load(&app::config_dir().join("state.json")).single_instance && single_instance::forward(&app::config_dir(), launch_profile.as_deref()) {
        return Ok(());
    }
    // One identity for the taskbar button, the Jump List and the shortcut it was pinned from.
    jumplist::init();
    // The same picture as the one embedded in the Windows executable, so the window, taskbar and
    // title bar agree with Explorer (and other systems, which cannot embed it, get it too).
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).expect("the icon is a PNG");
    let mut viewport = eframe::egui::ViewportBuilder::default().with_inner_size([830.0, 580.0]).with_title("VT520").with_icon(icon);
    // Where the window was when the app was last closed.
    if let Some(w) = state::State::load(&app::config_dir().join("state.json")).window.filter(|w| w.is_sane()) {
        // The screen may not be the one it was left on: bring the window onto this one.
        let w = w.fitted(state::screen_bounds(), state::screen_scale());
        viewport = viewport.with_inner_size([w.width, w.height]).with_position([w.x, w.y]);
        if w.maximized {
            viewport = viewport.with_maximized(true);
        }
    }
    // With no graphics hardware the window is drawn by the CPU, a frame at a time, which is far too slow for typing:
    // the app then runs in a window loop of its own that redraws only what changed.
    if use_software_renderer() {
        return softwin::run(launch_profile, viewport).map_err(eframe::Error::AppCreation);
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    options.wgpu_options.surface = present_config();
    if let Some(wanted) = std::env::var("VT520_ADAPTER").ok().map(|v| v.trim().to_lowercase()).filter(|v| !v.is_empty()) {
        options.wgpu_options.wgpu_setup = adapter_named(wanted);
    }
    // Num Lock, the keypad's top row and Alt+F3..F10 never reach egui; take them from the message loop.
    #[cfg(windows)]
    {
        options.event_loop_builder = Some(Box::new(|b| winkeys::install(b)));
    }
    let creator: eframe::AppCreator<'_> = Box::new(move |cc| {
        let renderer = cc.wgpu_render_state.as_ref().map_or_else(String::new, |r| {
            let i = r.adapter.get_info();
            format!("{} ({:?}, {:?})", i.name, i.backend, i.device_type)
        });
        Ok(Box::new(app::App::new(&cc.egui_ctx, renderer, launch_profile)))
    });
    // Elsewhere there is no message hook, so the app runs on our own event loop with a key tap on it.
    #[cfg(not(windows))]
    {
        keytap::run(options, creator)
    }
    #[cfg(windows)]
    {
        eframe::run_native("VT520", options, creator)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_profile_argument_is_found_in_either_form() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(super::profile_argument(args(&["--profile", "42"])), Some("42".into()));
        assert_eq!(super::profile_argument(args(&["--foreground", "--profile=My host"])), Some("My host".into()));
        assert_eq!(super::profile_argument(args(&["--profile"])), None);
        assert_eq!(super::profile_argument(args(&["--foreground"])), None);
    }

    #[test]
    fn the_version_is_major_minor_build() {
        let parts: Vec<u32> = super::VERSION.split('.').map(|p| p.parse().expect("a number")).collect();
        assert_eq!(parts.len(), 3, "{}", super::VERSION);
        assert!(parts[2] >= 1, "the build number starts at 1");
    }
}
