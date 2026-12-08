#[cfg(feature = "desktop")]
mod desktop;
#[cfg(feature = "desktop")]
mod platform;

fn main() {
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
