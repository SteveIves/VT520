//! Numbers the build. The version is `major.minor.build`: major and minor are set by hand in the
//! workspace `Cargo.toml`; the build number lives in `build-number.txt` at the workspace root and goes
//! up by one each time this script runs, which is whenever the code of the app or the crates it
//! uses has changed since the last build. The file is not tracked by git, so a fresh checkout
//! starts again at 1.
//!
//! The release workflow sets `VT520_BUILD` to the number it has chosen; that number is used as it
//! is, and the counter file is left alone.
//!
//! For Windows it also embeds the icon (`assets/icon.ico`) and the version in the executable, so
//! Explorer, shortcuts and the taskbar show the icon without the program having to be running.

use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("run by cargo")).join("..").join("..");
    println!("cargo:rerun-if-env-changed=VT520_BUILD");
    let build = match std::env::var("VT520_BUILD") {
        Ok(v) => v.trim().parse::<u64>().ok().filter(|n| (1..=65535).contains(n)).unwrap_or_else(|| panic!("VT520_BUILD must be a number from 1 to 65535, not {v:?}")),
        Err(_) => {
            let file = root.join("build-number.txt");
            let build = std::fs::read_to_string(&file).ok().and_then(|t| t.trim().parse::<u64>().ok()).unwrap_or(0) + 1;
            if let Err(e) = std::fs::write(&file, format!("{build}\n")) {
                println!("cargo:warning=could not save the build number: {e}");
            }
            build
        }
    };
    println!("cargo:rustc-env=VT520_BUILD={build}");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        embed_windows_resources(build);
    }

    // Run again when any code that goes into the app changes (the counter file itself is not listed,
    // or every build would trigger another).
    println!("cargo:rerun-if-changed=assets/icon.ico");
    for path in ["src", "Cargo.toml", "../vt520-core/src", "../vt520-keyboard/src", "../vt520-setup/src", "../vt520-setup/data"] {
        println!("cargo:rerun-if-changed={path}");
    }
}

/// Put the icon and the version into the executable's resources.
fn embed_windows_resources(build: u64) {
    let number = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let (major, minor) = (number("CARGO_PKG_VERSION_MAJOR"), number("CARGO_PKG_VERSION_MINOR"));
    let version = format!("{major}.{minor}.{build}");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico")
        .set("ProductName", "VT520")
        .set("FileDescription", "VT520 terminal emulator")
        .set("ProductVersion", &version)
        .set("FileVersion", &version)
        .set_version_info(winresource::VersionInfo::FILEVERSION, (major << 48) | (minor << 32) | (build << 16))
        .set_version_info(winresource::VersionInfo::PRODUCTVERSION, (major << 48) | (minor << 32) | (build << 16));
    if let Err(e) = res.compile() {
        // The program works without it; only the icon in Explorer and on shortcuts is lost.
        println!("cargo:warning=could not embed the icon and version: {e}");
    }
}
