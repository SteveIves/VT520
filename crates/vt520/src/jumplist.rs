//! The Windows taskbar's Jump List: right-click the app's button (or its Start menu entry) and the
//! recent profiles are listed under "Recent profiles". Choosing one starts `vt520.exe --profile <id>`.
//!
//! Everything here is a convenience, so failures are ignored. On other systems the functions do
//! nothing.

/// The identity the taskbar groups windows, pinned shortcuts and Jump Lists by. The Start menu
/// shortcut in `packaging/windows/vt520.wxs` carries the same one, so a pinned copy shows the same list.
#[cfg(windows)]
const APP_ID: &str = "SteveIves.VT520";

#[cfg(not(windows))]
pub fn init() {}

#[cfg(not(windows))]
pub fn update(_profiles: Vec<(u64, String)>) {}

/// Set the app's identity. Call before the window is created.
#[cfg(windows)]
pub fn init() {
    use windows::core::HSTRING;
    // SAFETY: a plain call with a valid, NUL-terminated string.
    let _ = unsafe { windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(APP_ID)) };
}

/// Replace the Jump List's "Recent profiles" with these `(id, name)` pairs, in order. Done on a
/// thread of its own so a slow shell never holds up the window.
#[cfg(windows)]
pub fn update(profiles: Vec<(u64, String)>) {
    std::thread::spawn(move || {
        // One list at a time: a second update waits for the first.
        static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one_at_a_time = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        let _ = build(&profiles);
    });
}

#[cfg(windows)]
fn build(profiles: &[(u64, String)]) -> windows::core::Result<()> {
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::{DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW, ShellLink};
    use windows::core::{HSTRING, Interface, w};

    /// The Title property of an item (`PKEY_Title`).
    const TITLE: PROPERTYKEY = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0xF29F85E0_4FF9_1068_AB91_08002B27B3D9), pid: 2 };

    let exe = std::env::current_exe().map_err(|_| windows::core::Error::from_hresult(windows::core::HRESULT(-1)))?;
    let exe = HSTRING::from(exe.as_os_str());

    // SAFETY: COM calls on this thread, which is initialised for them here and un-initialised at the
    // end; every pointer passed is to a live value.
    unsafe {
        let initialised = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let result = (|| {
            let list: ICustomDestinationList = CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
            list.SetAppID(&HSTRING::from(APP_ID))?;
            let mut slots = 0u32;
            let removed: IObjectArray = list.BeginList(&mut slots)?;
            // What the user has taken off the list must not be put back.
            let mut hidden = Vec::new();
            for i in 0..removed.GetCount()? {
                if let Ok(link) = removed.GetAt::<IShellLinkW>(i) {
                    let mut buf = [0u16; 512];
                    if link.GetArguments(&mut buf).is_ok() {
                        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                        hidden.push(String::from_utf16_lossy(&buf[..n]));
                    }
                }
            }
            let items: IObjectCollection = CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
            let mut added = 0;
            for (id, name) in profiles.iter().take(slots.max(1) as usize) {
                let args = format!("--profile {id}");
                if hidden.contains(&args) {
                    continue;
                }
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                link.SetPath(&exe)?;
                link.SetArguments(&HSTRING::from(args))?;
                link.SetIconLocation(&exe, 0)?;
                link.SetDescription(&HSTRING::from(format!("Connect {name}")))?;
                let store: IPropertyStore = link.cast()?;
                store.SetValue(&TITLE, &PROPVARIANT::from(name.as_str()))?;
                store.Commit()?;
                items.AddObject(&link)?;
                added += 1;
            }
            if added > 0 {
                list.AppendCategory(w!("Recent profiles"), &items.cast::<IObjectArray>()?)?;
            }
            list.CommitList()
        })();
        if initialised {
            CoUninitialize();
        }
        result
    }
}
