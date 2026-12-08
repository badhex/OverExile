//! Small, separate executable that only applies verified portable updates.
use std::{path::Path, process::ExitCode};

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() == 1 && (args[0] == "--version" || args[0] == "-V") {
        println!("OverExile updater {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if args.len() == 2 && args[0] == "--ticket" {
        return match overexile::update::run_worker(Path::new(&args[1])) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("OverExile updater: {error:#}");
                ExitCode::FAILURE
            }
        };
    }
    eprintln!("Usage: overexile-updater --version | --ticket TICKET");
    ExitCode::from(2)
}
