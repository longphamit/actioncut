//! Puts the logo into the Windows programs, where shortcuts and the taskbar find it.

fn main() {
    println!("cargo:rerun-if-changed=packaging/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let done = winresource::WindowsResource::new().set_icon("packaging/icon.ico").compile();
        // The programs work without it, for example where the Windows SDK is missing.
        if let Err(e) = done {
            println!("cargo:warning=no icon in the programs: {e}");
        }
    }
}