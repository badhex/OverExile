// Keep the test harness attached to Cargo's console so its Node subprocesses
// cannot open console windows over the Windows desktop pixel test.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(feature = "desktop")]
mod desktop;
#[cfg(feature = "desktop")]
mod platform;

fn main() {
    // Explorer launches directly into the tray. Explicit command-line options
    // can still print diagnostics to the terminal that launched OverExile.
    #[cfg(windows)]
    if std::env::args_os().len() > 1 {
        use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
    // The release packager and updater can verify the binary without
    // starting a GUI, importing builds, or touching a browser profile.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--version" || arg == "-V")
    {
        println!("OverExile {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    #[cfg(feature = "desktop")]
    if let Err(error) = desktop::run() {
        eprintln!("OverExile: {error:#}");
        std::process::exit(1);
    }
    #[cfg(not(feature = "desktop"))]
    eprintln!("Build with the default desktop feature to run OverExile.");
}
