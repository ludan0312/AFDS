#![forbid(unsafe_code)]
//! Separate Docker entrypoint. The relay never mounts the issuing key.
#[cfg(unix)]
mod enrollment;
fn main() {
    #[cfg(unix)]
    if enrollment::run().is_ok() {
        return;
    }
    eprintln!(
        "Enrollment unavailable. Check command, permissions, policy, validity and issuer chain."
    );
    std::process::exit(1)
}
