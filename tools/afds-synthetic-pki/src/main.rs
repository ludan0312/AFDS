use std::{env, path::PathBuf, process::ExitCode};

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let Some(dir) = args.next().map(PathBuf::from) else {
        eprintln!("usage: afds-synthetic-pki OUTPUT_DIRECTORY");
        return ExitCode::FAILURE;
    };
    if args.next().is_some() {
        return ExitCode::FAILURE;
    }
    match afds_synthetic_pki::provision(&dir) {
        Ok(pki) => {
            let path = dir.join("policy.json");
            let body = serde_json::to_vec_pretty(&pki.default_policy()).expect("JSON serializes");
            if std::fs::write(&path, body).is_err() {
                return ExitCode::FAILURE;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
            println!("TEST-ONLY SYNTHETIC PKI WRITTEN");
            ExitCode::SUCCESS
        }
        Err(_) => {
            eprintln!("synthetic PKI generation failed");
            ExitCode::FAILURE
        }
    }
}
