#![forbid(unsafe_code)]

#[cfg(unix)]
mod unix_main {
    use std::{env, path::PathBuf, process::ExitCode};

    pub fn entry() -> ExitCode {
        let mut args = env::args().skip(1);
        match args.next().as_deref() {
            Some("version") if args.next().is_none() => {
                println!("afds-nas {}", env!("CARGO_PKG_VERSION"));
                ExitCode::SUCCESS
            }
            Some("healthcheck") => {
                let socket = option(&mut args, "--socket")
                    .unwrap_or_else(|| PathBuf::from("/tmp/afds/health.sock"));
                if args.next().is_some() {
                    return unavailable();
                }
                match afds_nas::server::healthcheck(&socket) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(_) => unavailable(),
                }
            }
            Some("serve") => {
                let config = option(&mut args, "--config");
                let runtime_dir = option(&mut args, "--runtime-dir")
                    .unwrap_or_else(|| PathBuf::from("/tmp/afds"));
                if args.next().is_some() {
                    return unavailable();
                }
                let Some(config) = config else {
                    return unavailable();
                };
                let runtime = match tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(_) => return unavailable(),
                };
                match runtime.block_on(afds_nas::server::run(config, runtime_dir)) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(_) => unavailable(),
                }
            }
            _ => unavailable(),
        }
    }

    fn option(args: &mut impl Iterator<Item = String>, name: &str) -> Option<PathBuf> {
        if args.next().as_deref() == Some(name) {
            args.next().map(PathBuf::from)
        } else {
            None
        }
    }

    fn unavailable() -> ExitCode {
        // Deliberately generic: no paths, identities, keys or payloads.
        eprintln!("AFDS unavailable");
        ExitCode::FAILURE
    }
}

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    unix_main::entry()
}

#[cfg(not(unix))]
fn main() {
    eprintln!("AFDS NAS requires Unix");
    std::process::exit(1);
}
