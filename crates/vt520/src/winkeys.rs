//! Keys egui cannot see, taken from below it.
//!
//! egui has no Num Lock key, cannot tell the numeric keypad from the main block, and on Windows never
//! receives Alt+F4 (Windows closes the window first). On Windows this module sees the raw keyboard
//! messages before winit does; elsewhere `keytap` sees winit's keyboard events before eframe does.
//! Either way, for the keys below it consumes them and queues a [`KeyEvent`] for the app instead:
//!
//! - Num Lock, keypad `/`, `*` and `-` are PF1 to PF4, as on a VT keyboard.
//! - The rest of the keypad (digits, `.`, `+` and its Enter) is sent as keypad keys, so it follows
//!   Application Keypad mode. egui reports the keypad's Enter as the main Enter (a RETURN) and its
//!   digits as typed text, so without this an application such as EDT cannot tell them apart.
//! - Alt+F3 to Alt+F10 are F13 to F20 (Alt+F4 included, so it no longer closes the window).
//! - Ctrl+Insert and Shift+Delete are the Insert Here and Remove keys with a modifier. egui-winit
//!   takes them on Windows for copy and cut, which the app would then send as Ctrl+C (interrupt)
//!   and Ctrl+X. Shift+Insert stays a paste.
//!
//! All of this applies only while [`set_active`] says the keys are going to a connected terminal. In the
//! Profiles view, in a dialog, in a disconnected tab or with another window in front, the hook lets
//! every message through (Alt+F4 closes the window, Num Lock is Num Lock) and Num Lock is put back.
//! While active on Windows, the keypad is kept in numeric mode: Num Lock is switched back on
//! whenever it is found off. Elsewhere the keypad is read by physical key, so the lock state does
//! not matter (and cannot be changed from here).

use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use vt520_keyboard::KeyEvent;

static QUEUE: Mutex<Vec<KeyEvent>> = Mutex::new(Vec::new());
static CTX: OnceLock<egui::Context> = OnceLock::new();
/// Keys are going to a connected terminal, so the hook (or tap) is in force.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Give the hook the context to wake once the app has one (it is installed first). A consumed key
/// gives egui nothing to repaint for, so a queued key must wake it itself.
pub fn set_context(ctx: egui::Context) {
    let _ = CTX.set(ctx);
}

pub(crate) fn is_active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

pub(crate) fn queue(ev: KeyEvent) {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).push(ev);
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

/// Everything the hook has queued since the last call.
pub fn take() -> Vec<KeyEvent> {
    std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Say whether keys are going to a connected terminal. Cheap enough to call every frame. On Windows,
/// going active switches Num Lock on and going inactive puts it back as it was.
pub fn set_active(active: bool) {
    let was = ACTIVE.swap(active, Ordering::SeqCst);
    #[cfg(windows)]
    {
        if active {
            win::activate();
        } else if was {
            win::deactivate();
        }
    }
    #[cfg(not(windows))]
    let _ = was;
}

#[cfg(windows)]
pub use win::install;

#[cfg(windows)]
pub(crate) mod win {
    use super::{is_active, queue};
    use crate::input::function_event;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
    use vt520_keyboard::{Key, KeyEvent, Mods, Pad};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_ADD, VK_CONTROL, VK_DECIMAL, VK_DELETE, VK_DIVIDE,
        VK_F10, VK_F3, VK_INSERT, VK_MENU, VK_MULTIPLY, VK_NUMLOCK, VK_NUMPAD0, VK_NUMPAD9, VK_RETURN, VK_SHIFT, VK_SUBTRACT,
    };
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetForegroundWindow, GetMessageExtraInfo, GetMessageW, GetWindowThreadProcessId, PeekMessageW,
        PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
        PM_NOREMOVE, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_USER,
    };
    use winit::platform::windows::EventLoopBuilderExtWindows;

    /// Tags the Num Lock presses this module sends itself, so the hook can tell them from the user's.
    const OWN_INPUT: usize = 0x5652_3532;

    /// The Num Lock state found when the app first looked: 0 unknown, 1 was off, 2 was on.
    static ORIGINAL: AtomicU8 = AtomicU8::new(0);
    /// A Num Lock press of our own is on its way through the message queue.
    static TOGGLE_PENDING: AtomicBool = AtomicBool::new(false);

    /// Put the hook on the event loop.
    pub fn install<T: 'static>(builder: &mut winit::event_loop::EventLoopBuilder<T>) {
        builder.with_msg_hook(|msg| {
            // SAFETY: winit passes a pointer to the MSG it has just retrieved.
            let msg = unsafe { &*(msg as *const MSG) };
            on_message(msg.message, msg.wParam as u16, msg.lParam as usize)
        });
    }

    fn held(vk: u16) -> bool {
        // SAFETY: GetKeyState has no preconditions.
        unsafe { GetKeyState(i32::from(vk)) < 0 }
    }

    fn pf(n: u8) -> KeyEvent {
        KeyEvent::new(Key::Pf(n), Mods { shift: held(VK_SHIFT), ctrl: held(VK_CONTROL), alt: held(VK_MENU), extend: false })
    }

    /// The keypad key a virtual key stands for, if it is one. The keypad's Enter has the same virtual
    /// key as the main one and is told apart by the "extended" bit of the message's `lParam`. (With
    /// Num Lock on, which the app keeps while a terminal has the keyboard, the digits and the
    /// decimal point have their own virtual keys.)
    pub(super) fn keypad_key(vk: u16, extended: bool) -> Option<Pad> {
        match vk {
            VK_NUMPAD0..=VK_NUMPAD9 => Some(Pad::Digit((vk - VK_NUMPAD0) as u8)),
            VK_DECIMAL => Some(Pad::Decimal),
            VK_ADD => Some(Pad::Plus),
            VK_RETURN if extended => Some(Pad::Enter),
            _ => None,
        }
    }

    /// True when the message was ours and winit must not see it. `lparam` is the message's `lParam`.
    pub(super) fn on_message(message: u32, vk: u16, lparam: usize) -> bool {
        let down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
        let up = message == WM_KEYUP || message == WM_SYSKEYUP;
        if !down && !up {
            return false;
        }
        if vk == VK_NUMLOCK {
            // SAFETY: GetMessageExtraInfo has no preconditions.
            let ours = unsafe { GetMessageExtraInfo() } as usize == OWN_INPUT;
            if ours {
                if up {
                    TOGGLE_PENDING.store(false, Ordering::SeqCst);
                }
                return true;
            }
            if !is_active() {
                return false;
            }
            if down {
                queue(pf(1));
            } else {
                keep_num_lock_on();
            }
            return true;
        }
        if !is_active() {
            return false;
        }
        let pad = match vk {
            VK_DIVIDE => Some(2),
            VK_MULTIPLY => Some(3),
            VK_SUBTRACT => Some(4),
            _ => None,
        };
        if let Some(n) = pad {
            if down {
                queue(pf(n));
            }
            return true;
        }
        if let Some(p) = keypad_key(vk, lparam >> 24 & 1 != 0) {
            if down {
                queue(KeyEvent::new(Key::Keypad(p), Mods { shift: held(VK_SHIFT), ctrl: held(VK_CONTROL), alt: held(VK_MENU), extend: false }));
            }
            return true;
        }
        // Windows' clipboard chords on Insert and Delete: keep egui-winit from turning them into
        // copy and cut, and send the keys themselves.
        if let Some(key) = clipboard_chord(vk, held(VK_SHIFT), held(VK_CONTROL)) {
            if down {
                queue(KeyEvent::new(key, Mods { shift: held(VK_SHIFT), ctrl: held(VK_CONTROL), alt: held(VK_MENU), extend: false }));
            }
            return true;
        }
        // Alt+F3..F10 arrive as system keys (Alt held), and Windows would act on Alt+F4 and Alt+F10.
        if (VK_F3..=VK_F10).contains(&vk) && (message == WM_SYSKEYDOWN || message == WM_SYSKEYUP) {
            if down {
                let n = (vk - VK_F3) as u8 + 3;
                queue(function_event(n, held(VK_SHIFT), held(VK_CONTROL), true));
            }
            return true;
        }
        false
    }

    /// The id of the thread that runs the low-level keyboard hook: 0 while there is none, and [`STARTING`] while
    /// one is being started.
    pub(super) static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);
    const STARTING: u32 = u32::MAX;

    /// A connected terminal now has the keyboard.
    pub(super) fn activate() {
        install_ll_hook();
        keep_num_lock_on();
    }

    /// It does not any more.
    pub(super) fn deactivate() {
        remove_ll_hook();
        restore_num_lock();
    }

    /// Num Lock toggles in the system before a window is sent the key, so the message hook cannot stop
    /// it, and the app would have to toggle it back (which anything watching the lock, such as a
    /// laptop's on-screen display, reports as on, off, on). A low-level hook runs before the system
    /// acts on the key, and a key it swallows toggles nothing. It exists only while a terminal has
    /// the keyboard, because it is called for every key in the session.
    ///
    /// Windows calls the hook on the thread that installed it, and holds up every key in the session until it
    /// has. On the window's own thread that meant every key, in every program, waited for whatever frame the
    /// window was drawing, which on a slow machine is long enough to feel. So the hook has a thread of its
    /// own, which does nothing else.
    pub(super) fn install_ll_hook() {
        if HOOK_THREAD.compare_exchange(0, STARTING, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return;
        }
        let started = std::thread::Builder::new().name("keyboard-hook".into()).spawn(|| {
            // SAFETY: a null module name gives this executable's handle; `ll_proc` has the hook signature.
            let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_proc), GetModuleHandleW(std::ptr::null()), 0) };
            if hook.is_null() {
                // The message hook's toggle-it-back path is the fallback.
                HOOK_THREAD.store(0, Ordering::SeqCst);
                return;
            }
            // SAFETY: a zeroed MSG is a valid thing to hand to the message functions, which fill it in. Asking
            // for a message (one that never comes) gives this thread its queue, which a quit message needs.
            let mut msg: MSG = unsafe { std::mem::zeroed() };
            unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), WM_USER, WM_USER, PM_NOREMOVE) };
            // SAFETY: no preconditions.
            HOOK_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
            // The hook is called from inside this wait. It ends when `remove_ll_hook` posts a quit message.
            // SAFETY: `msg` is a valid MSG; a null window means this thread's own messages.
            while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {}
            // SAFETY: `hook` came from SetWindowsHookExW on this thread and is removed once.
            unsafe { UnhookWindowsHookEx(hook) };
            HOOK_THREAD.store(0, Ordering::SeqCst);
        });
        if started.is_err() {
            HOOK_THREAD.store(0, Ordering::SeqCst);
        }
    }

    /// Ask the hook's thread to remove the hook and end. It clears [`HOOK_THREAD`] itself when it has, so a
    /// terminal that takes the keyboard again straight away finds the hook still there or starts a new one.
    pub(super) fn remove_ll_hook() {
        let thread = HOOK_THREAD.load(Ordering::SeqCst);
        if thread != 0 && thread != STARTING {
            // SAFETY: a plain call; if the thread has gone it fails and there is nothing to do.
            unsafe { PostThreadMessageW(thread, WM_QUIT, 0, 0) };
        }
    }

    /// Is a window of this process in front? The hook sees every key in the session.
    fn our_window_in_front() -> bool {
        // SAFETY: these have no preconditions; the pid is written to a local.
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
            pid == GetCurrentProcessId()
        }
    }

    unsafe extern "system" fn ll_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 {
            // SAFETY: for HC_ACTION, lparam points to a KBDLLHOOKSTRUCT.
            let kb = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
            let down = wparam as u32 == WM_KEYDOWN || wparam as u32 == WM_SYSKEYDOWN;
            if swallow_num_lock(kb.vkCode, kb.flags, kb.dwExtraInfo, down, our_window_in_front) {
                return 1;
            }
        }
        // SAFETY: passing the arguments on unchanged.
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
    }

    /// The hook's decision: the user's own Num Lock press, while a terminal has the keyboard, is
    /// swallowed (its press becomes PF1). Our own injected presses go through.
    pub(super) fn swallow_num_lock(vk: u32, flags: u32, extra: usize, down: bool, in_front: impl Fn() -> bool) -> bool {
        if vk != u32::from(VK_NUMLOCK) || flags & LLKHF_INJECTED != 0 || extra == OWN_INPUT || !is_active() || !in_front() {
            return false;
        }
        if down {
            queue(KeyEvent::new(
                Key::Pf(1),
                Mods {
                    shift: async_held(VK_SHIFT),
                    ctrl: async_held(VK_CONTROL),
                    alt: async_held(VK_MENU),
                    extend: false,
                },
            ));
        }
        true
    }

    fn async_held(vk: u16) -> bool {
        // SAFETY: GetAsyncKeyState has no preconditions.
        unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
    }

    /// The key for Ctrl+Insert (any Ctrl) and Shift+Delete (any Shift), which egui-winit reads as copy
    /// and cut. Shift+Insert is paste, which the app wants, so it is not here.
    pub(super) fn clipboard_chord(vk: u16, shift: bool, ctrl: bool) -> Option<Key> {
        match vk {
            VK_INSERT if ctrl => Some(Key::Insert),
            VK_DELETE if shift => Some(Key::Delete),
            _ => None,
        }
    }

    fn num_lock_is_on() -> bool {
        // SAFETY: GetKeyState has no preconditions. The low bit is the toggle state.
        unsafe { GetKeyState(i32::from(VK_NUMLOCK)) & 1 != 0 }
    }

    fn press_num_lock() {
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_NUMLOCK, wScan: 0x45, dwFlags: flags, time: 0, dwExtraInfo: OWN_INPUT } },
        };
        let inputs = [key(0), key(KEYEVENTF_KEYUP)];
        TOGGLE_PENDING.store(true, Ordering::SeqCst);
        // SAFETY: `inputs` is a valid array of INPUT of the stated size.
        let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
        if sent == 0 {
            TOGGLE_PENDING.store(false, Ordering::SeqCst);
        }
    }

    /// Make sure Num Lock is on, so the keypad sends numerals. Cheap enough to call every frame.
    pub(super) fn keep_num_lock_on() {
        let on = num_lock_is_on();
        let _ = ORIGINAL.compare_exchange(0, if on { 2 } else { 1 }, Ordering::SeqCst, Ordering::SeqCst);
        if !on && !TOGGLE_PENDING.load(Ordering::SeqCst) {
            press_num_lock();
        }
    }

    /// Leave Num Lock as it was before it was first switched on, and forget that, so the next time
    /// the terminal is active it is looked at afresh.
    pub(super) fn restore_num_lock() {
        let was_off = ORIGINAL.swap(0, Ordering::SeqCst) == 1;
        if was_off && num_lock_is_on() && !TOGGLE_PENDING.load(Ordering::SeqCst) {
            press_num_lock();
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use vt520_keyboard::{Key, Pad};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ADD, VK_DECIMAL, VK_DIVIDE, VK_F4, VK_F5, VK_NUMPAD7, VK_RETURN, VK_SUBTRACT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP};

    // The queue and the active flag are shared by the whole process, so these tests take turns.
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn the_keyboard_hook_runs_on_a_thread_of_its_own_and_goes_when_asked() {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let wait_for = |want: &dyn Fn(u32) -> bool| {
            let end = Instant::now() + Duration::from_secs(5);
            while Instant::now() < end {
                if want(win::HOOK_THREAD.load(Ordering::SeqCst)) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            false
        };
        win::install_ll_hook();
        assert!(wait_for(&|t| t != 0 && t != u32::MAX), "the hook thread starts");
        // Asking again does not start another.
        let first = win::HOOK_THREAD.load(Ordering::SeqCst);
        win::install_ll_hook();
        assert_eq!(win::HOOK_THREAD.load(Ordering::SeqCst), first);
        win::remove_ll_hook();
        assert!(wait_for(&|t| t == 0), "the hook thread removes the hook and ends");
    }

    #[test]
    fn hook_turns_the_keys_egui_cannot_see_into_events() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        take();
        // Not in a connected terminal: everything goes through untouched.
        super::ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(!win::on_message(WM_KEYDOWN, VK_DIVIDE, 0));
        assert!(!win::on_message(WM_SYSKEYDOWN, VK_F4, 0), "Alt+F4 closes the window there");
        assert!(!win::on_message(WM_KEYDOWN, VK_RETURN, 1 << 24), "the keypad is not ours outside a terminal");
        assert!(take().is_empty());
        super::ACTIVE.store(true, std::sync::atomic::Ordering::SeqCst);
        // Keypad / and - are PF2 and PF4; the release is swallowed without an event.
        assert!(win::on_message(WM_KEYDOWN, VK_DIVIDE, 0));
        assert!(win::on_message(WM_KEYUP, VK_DIVIDE, 0));
        assert!(win::on_message(WM_KEYDOWN, VK_SUBTRACT, 0));
        // Alt+F4 is F14 (not a closed window) and Alt+F5 is F15.
        assert!(win::on_message(WM_SYSKEYDOWN, VK_F4, 0));
        assert!(win::on_message(WM_SYSKEYUP, VK_F4, 0));
        assert!(win::on_message(WM_SYSKEYDOWN, VK_F5, 0));
        let keys: Vec<Key> = take().into_iter().map(|e| e.key).collect();
        assert_eq!(keys, vec![Key::Pf(2), Key::Pf(4), Key::F(14), Key::F(15)]);
        // The keypad's other keys are keypad keys: digits, the point, plus, and Enter (the extended
        // Return), but not the main Return.
        let extended = 1 << 24;
        assert!(win::on_message(WM_KEYDOWN, VK_NUMPAD7, 0));
        assert!(win::on_message(WM_KEYUP, VK_NUMPAD7, 0));
        assert!(win::on_message(WM_KEYDOWN, VK_DECIMAL, 0));
        assert!(win::on_message(WM_KEYDOWN, VK_ADD, 0));
        assert!(win::on_message(WM_KEYDOWN, VK_RETURN, extended));
        assert!(win::on_message(WM_KEYUP, VK_RETURN, extended));
        assert!(!win::on_message(WM_KEYDOWN, VK_RETURN, 0), "the main Return is egui's");
        let keys: Vec<Key> = take().into_iter().map(|e| e.key).collect();
        assert_eq!(
            keys,
            vec![Key::Keypad(Pad::Digit(7)), Key::Keypad(Pad::Decimal), Key::Keypad(Pad::Plus), Key::Keypad(Pad::Enter)]
        );
        // Plain F4 (no Alt) and ordinary keys are left to winit.
        assert!(!win::on_message(WM_KEYDOWN, VK_F4, 0));
        assert!(!win::on_message(WM_KEYDOWN, 0x41, 0));
        assert!(take().is_empty());
        super::ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    #[test]
    fn ctrl_insert_and_shift_delete_are_sent_as_keys_not_taken_as_copy_and_cut() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_DELETE, VK_INSERT};
        assert_eq!(win::clipboard_chord(VK_INSERT, false, true), Some(Key::Insert));
        assert_eq!(win::clipboard_chord(VK_DELETE, true, false), Some(Key::Delete));
        assert_eq!(win::clipboard_chord(VK_INSERT, true, false), None, "Shift+Insert is paste");
        assert_eq!(win::clipboard_chord(VK_INSERT, false, false), None);
        assert_eq!(win::clipboard_chord(VK_DELETE, false, true), None, "Ctrl+Delete is CAN, egui passes it on");
        assert_eq!(win::clipboard_chord(VK_DELETE, false, false), None);
    }

    #[test]
    fn the_low_level_hook_swallows_only_the_users_num_lock_in_an_active_terminal() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_NUMLOCK;
        use windows_sys::Win32::UI::WindowsAndMessaging::LLKHF_INJECTED;
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let vk = u32::from(VK_NUMLOCK);
        let front = || true;
        take();
        super::ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(!win::swallow_num_lock(vk, 0, 0, true, front), "not in a terminal");
        super::ACTIVE.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(!win::swallow_num_lock(vk, 0, 0, true, || false), "another window is in front");
        assert!(!win::swallow_num_lock(0x41, 0, 0, true, front), "other keys");
        assert!(!win::swallow_num_lock(vk, LLKHF_INJECTED, 0, true, front), "injected");
        assert!(!win::swallow_num_lock(vk, 0, 0x5652_3532, true, front), "our own press");
        assert!(take().is_empty());
        assert!(win::swallow_num_lock(vk, 0, 0, true, front));
        assert!(win::swallow_num_lock(vk, 0, 0, false, front), "the release is swallowed without an event");
        assert_eq!(take().into_iter().map(|e| e.key).collect::<Vec<_>>(), vec![Key::Pf(1)]);
        super::ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}
