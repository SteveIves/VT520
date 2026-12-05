//! The file picker the Preferences "Font to use" button opens: the system's Open dialog, shown on a
//! thread of its own so the window keeps repainting while it is up. Only Windows has one for now; elsewhere
//! [`AVAILABLE`] is false and the button is greyed out.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;

/// Whether this system can show a file picker.
pub const AVAILABLE: bool = cfg!(windows);

/// Open the picker for a font file. The result arrives on the channel: the chosen file, or `None` if the user
/// cancelled (or the dialog could not be shown).
#[cfg(windows)]
pub fn pick_font() -> Receiver<Option<PathBuf>> {
    let (tx, rx) = std::sync::mpsc::channel();
    // The dialog belongs to the window the user is working in, which is the foreground one now: that keeps
    // it in front of the app and blocks the app until it is closed.
    // SAFETY: a plain call with no arguments.
    let owner = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as isize;
    std::thread::spawn(move || {
        let _ = tx.send(open(owner).ok().flatten());
        crate::wake::wake();
    });
    rx
}

#[cfg(not(windows))]
pub fn pick_font() -> Receiver<Option<PathBuf>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = tx.send(None);
    rx
}

#[cfg(windows)]
fn open(owner: isize) -> windows::core::Result<Option<PathBuf>> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
    use windows::core::w;

    // SAFETY: COM calls on this thread, which is initialised for them here and un-initialised at the end;
    // every pointer passed is to a live value, and the name the shell allocates is freed once copied.
    unsafe {
        let initialised = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let result = (|| {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let filters = [
                COMDLG_FILTERSPEC { pszName: w!("Fonts (*.ttf, *.otf, *.ttc)"), pszSpec: w!("*.ttf;*.otf;*.ttc") },
                COMDLG_FILTERSPEC { pszName: w!("All files (*.*)"), pszSpec: w!("*.*") },
            ];
            dialog.SetFileTypes(&filters)?;
            dialog.SetTitle(w!("Font to use"))?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM)?;
            // Cancelling is an error from Show.
            if dialog.Show(Some(HWND(owner as *mut _))).is_err() {
                return Ok(None);
            }
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = name.to_string();
            CoTaskMemFree(Some(name.0 as *const _));
            Ok(path.ok().map(PathBuf::from))
        })();
        if initialised {
            CoUninitialize();
        }
        result
    }
}
