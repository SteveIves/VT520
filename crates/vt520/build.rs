//! Numbers the build. The version is `major.minor.build`: major and minor are set by hand in the
//! workspace `Cargo.toml`; the build number lives in `build-number.txt` at the workspace root and goes
//! up by one each time this script runs, which is whenever the code of the app or the crates it
//! uses has changed since the last build. The file is not tracked by git, so a fresh checkout
//! starts again at 1.

use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("run by cargo")).join("..").join("..");
    let file = root.join("build-number.txt");
    let build = std::fs::read_to_string(&file).ok().and_then(|t| t.trim().parse::<u64>().ok()).unwrap_or(0) + 1;
    if let Err(e) = std::fs::write(&file, format!("{build}\n")) {
        println!("cargo:warning=could not save the build number: {e}");
    }
    println!("cargo:rustc-env=VT520_BUILD={build}");

    // Run again when any code that goes into the app changes (the counter file itself is not listed,
    // or every build would trigger another).
    for path in ["src", "Cargo.toml", "../vt520-core/src", "../vt520-keyboard/src", "../vt520-setup/src", "../vt520-setup/data"] {
        println!("cargo:rerun-if-changed={path}");
    }
}
