#![deny(unsafe_code)]

#[cfg(unix)]
mod local;

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    match local::run() {
        Ok(state) => {
            println!("{state}");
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
