#![forbid(unsafe_code)]
fn main() {
    println!(
        "{} {} {} {} {}",
        afds_core::NAME,
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        afds_core::DEFAULT_PORT
    );
}
