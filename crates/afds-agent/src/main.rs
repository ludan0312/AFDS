#![deny(unsafe_code)]

#[cfg(unix)]
mod local;
#[cfg(unix)]
mod media;
#[cfg(all(unix, feature = "network"))]
mod network;
#[cfg(unix)]
mod ui;

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    match local::run() {
        Ok(state) => {
            if !state.is_empty() {
                println!("{state}");
            }
            std::process::ExitCode::SUCCESS
        }
        Err(_) => {
            eprintln!("AFDS unavailable");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(unix))]
fn main() {
    eprintln!("Unix only");
    std::process::exit(1);
}
