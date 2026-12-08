#[cfg(feature = "desktop")]
mod desktop;
#[cfg(feature = "desktop")]
mod platform;

#[cfg(feature = "desktop")]
fn main() {
    if let Err(error) = desktop::run() {
        eprintln!("OverExile: {error:#}");
        std::process::exit(1);
    }
}
#[cfg(not(feature = "desktop"))]
fn main() {
    eprintln!("Build with the default desktop feature to run OverExile.");
}
