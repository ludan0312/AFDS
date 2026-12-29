use std::{
    env,
    fs::{self, DirBuilder, OpenOptions, Permissions},
    io::{self, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use super::media::{self, Job};
pub(super) fn check(valid: bool) -> io::Result<()> {
    if valid {
        Ok(())
    } else {
        Err(io::ErrorKind::PermissionDenied.into())
    }
}

fn paths() -> io::Result<(PathBuf, PathBuf)> {
    #[cfg(target_os = "android")]
    return Ok(("/data/adb/afds".into(), "/data/adb/modules/afds".into()));
    #[cfg(not(target_os = "android"))]
    {
        let root = PathBuf::from(env::var_os("AFDS_TEST_ROOT").ok_or(io::ErrorKind::InvalidInput)?);
        check(root.is_absolute() && root.starts_with("/tmp") && root.canonicalize()? == root)?;
        Ok((root.join("afds"), root.join("module")))
    }
}

pub(super) fn verify(path: &Path, mode: u32) -> io::Result<()> {
    let meta = path.symlink_metadata()?;
    check(
        meta.uid() == 0
            && meta.gid() == 0
            && meta.mode() == mode
            && (meta.is_dir() || meta.nlink() == 1),
    )
}

fn directory(path: &Path, create: bool) -> io::Result<()> {
    if create && !path.try_exists()? {
        DirBuilder::new().mode(0o700).create(path)?;
    }
    verify(path, 0o40700)
}

fn enabled(module: &Path) -> io::Result<bool> {
    Ok(module.is_dir()
        && !module.join("disable").try_exists()?
        && !module.join("remove").try_exists()?)
}

fn timeout(stream: &UnixStream) -> io::Result<()> {
    let t = Some(Duration::from_millis(150));
    stream.set_read_timeout(t)?;
    stream.set_write_timeout(t)
}

// Android's std::fs::File::try_lock is unsupported on this toolchain.
#[allow(unsafe_code)]
pub(super) fn lock_exclusive(file: &fs::File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn flock(fd: i32, operation: i32) -> i32;
    }
    const LOCK_EX: i32 = 2;
    const LOCK_NB: i32 = 4;
    // SAFETY: Linux and Android flock take two ints. The borrowed file stays open.
    if unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn serve(dir: &Path, module: &Path) -> io::Result<()> {
    let lock = dir.join("agent.lock");
    if lock.symlink_metadata().is_ok() {
        verify(&lock, 0o100600)?;
    }
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&lock)?;
    verify(&lock, 0o100600)?;
    lock_exclusive(&file)?;
    check(enabled(module)?)?;
    media::clear_fifo(dir)?;
    let path = dir.join("control.sock");
    if path.symlink_metadata().is_ok() {
        verify(&path, 0o140600)?;
        fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, Permissions::from_mode(0o600))?;
    verify(&path, 0o140600)?;
    listener.set_nonblocking(true)?;
    let mut state = "idle";
    let mut deadline = Instant::now();
    let mut visible = deadline;
    let mut job: Option<Job> = None;
    let mut pad = crate::ui::Pad::default();
    #[cfg(feature = "network")]
    let network_dir = dir.parent().unwrap_or(dir).join("network");
    #[cfg(feature = "network")]
    let mut network: Option<crate::network::Controller> =
        if crate::network::auto_connect_requested(&network_dir) {
            Some(crate::network::Controller::start(network_dir.clone()))
        } else {
            None
        };
    let result = (|| -> io::Result<()> {
        while enabled(module)? {
            let now = Instant::now();
            // Manual-start mode requires a live owner WebUI. Auto mode is the
            // owner's explicit standing opt-in and survives an absent WebView.
            #[cfg(feature = "network")]
            if network.as_ref().is_some_and(|link| !link.is_automatic()) && now >= visible {
                network = None;
            }
            if pad.busy() && (pad.expired() || now >= visible) {
                break;
            }
            if (state != "idle" && now >= deadline)
                || ((job.is_some() || state != "idle") && now >= visible)
            {
                break;
            }
            if let Some(active) = job.as_mut()
                && active.tick()?
            {
                job = None;
            }
            let (mut conn, _) = match listener.accept() {
                Ok(c) => c,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(if job.is_some() { 2 } else { 40 }));
                    continue;
                }
                Err(e) => return Err(e),
            };
            timeout(&conn)?;
            let mut buf = [0; 1];
            if conn.read_exact(&mut buf).is_err() {
                continue;
            }
            let now = Instant::now();
            if (state != "idle" && now >= deadline)
                || ((job.is_some() || state != "idle") && now >= visible)
            {
                break;
            }
            #[cfg(feature = "network")]
            if buf[0] == b'N' {
                let mut bytes = [0; 80];
                conn.read_exact(&mut bytes)?;
                let word = std::str::from_utf8(&bytes)
                    .unwrap_or("")
                    .trim_end_matches('\0');
                let reply = crate::network::command(word, &mut network, &network_dir);
                conn.write_all(reply.as_bytes())?;
                continue;
            }
            if buf[0] == b'U' {
                let mut bytes = [0; 80];
                conn.read_exact(&mut bytes)?;
                let word = std::str::from_utf8(&bytes)
                    .unwrap_or("")
                    .trim_end_matches('\0');
                let reply = if word == "ui-report" {
                    pad.report()
                } else if state == "idle" && job.is_none() {
                    match pad.handle(word, module, visible) {
                        Ok(v) => v,
                        Err(_) => {
                            let _ = conn.write_all(b"denied");
                            if pad.busy() {
                                break;
                            }
                            continue;
                        }
                    }
                } else {
                    "denied".to_string()
                };
                conn.write_all(reply.as_bytes())?;
                continue;
            }
            if pad.busy() && buf[0] != b'x' {
                if now >= visible || pad.expired() {
                    break;
                }
                if buf[0] == b'v' {
                    visible = now + Duration::from_secs(4);
                }
                conn.write_all(if matches!(buf[0], b'?' | b'v') {
                    pad.state().as_bytes()
                } else {
                    b"denied"
                })?;
                continue;
            }
            if matches!(buf[0], b'P' | b'B' | b'V')
                && state == "idle"
                && job.is_none()
                && now < visible
            {
                job = Some(Job::pending(dir, conn, buf[0])?);
                continue;
            }
            if buf[0] == b'v' {
                visible = now + Duration::from_secs(4);
                if let Some(active) = &job {
                    conn.write_all(active.prompt().as_bytes())?;
                    continue;
                }
            }
            let keep_auto_link = {
                #[cfg(feature = "network")]
                {
                    state == "idle"
                        && job.is_none()
                        && !pad.busy()
                        && network
                            .as_ref()
                            .is_some_and(crate::network::Controller::is_automatic)
                }
                #[cfg(not(feature = "network"))]
                {
                    false
                }
            };
            let answer = match buf[0] {
                b'?' | b'v' => job.as_ref().map_or(state, Job::state),
                b'!' if job.is_some() => {
                    let mut id = [0; media::ID_BYTES];
                    conn.read_exact(&mut id)?;
                    check(Instant::now() < visible)?;
                    let active = job.as_mut().unwrap();
                    active.approve(&id)?;
                    active.state()
                }
                b'r' if state == "idle" && job.is_none() => {
                    state = "pending";
                    deadline = now + Duration::from_secs(30);
                    visible = now + Duration::from_secs(4);
                    state
                }
                b'y' if state == "pending" => {
                    state = "authorized";
                    deadline = now + Duration::from_secs(30);
                    state
                }
                // `stop` is also the WebUI-visibility command. In the owner's
                // auto-link mode it must not tear down an idle background link.
                // Explicit manual stop uses `halt` (UI button/action.sh).
                b'x' if keep_auto_link => state,
                b'x' | b'H' => "stopped",
                _ => "denied",
            };
            if conn.write_all(answer.as_bytes()).is_err() || answer == "stopped" {
                break;
            }
        }
        Ok(())
    })();
    drop(job);
    drop(pad);
    drop(listener);
    #[cfg(feature = "network")]
    drop(network);
    fs::remove_file(path)?;
    result
}

fn cleanup(dir: &Path, base: &Path) -> io::Result<()> {
    let lock = dir.join("agent.lock");
    if lock.try_exists()? {
        verify(&lock, 0o100600)?;
        let file = OpenOptions::new().write(true).open(&lock)?;
        lock_exclusive(&file)?;
        media::clear_fifo(dir)?;
        let path = dir.join("control.sock");
        if path.try_exists()? {
            verify(&path, 0o140600)?;
            fs::remove_file(path)?;
        }
        fs::remove_file(lock)?;
    }
    // Keep any unrelated files or future configuration intact.
    for path in [dir, base] {
        if fs::read_dir(path)?.next().is_none() {
            fs::remove_dir(path)?;
        }
    }
    Ok(())
}

pub fn run() -> io::Result<&'static str> {
    let args: Vec<_> = env::args().collect();
    let (base, module) = paths()?;
    #[cfg(feature = "network")]
    {
        if args.len() == 2
            && matches!(
                args[1].as_str(),
                "cert-status" | "cert-request" | "cert-poll" | "cert-renew" | "cert-cancel"
            )
        {
            crate::network::enroll::cli(&base, &args[1])?;
            return Ok("");
        }
        let network_dir = base.join("network");
        if args.len() == 2 && args[1] == "blocklist-get" {
            println!("{}", crate::network::blocklist_get_json(&network_dir)?);
            return Ok("");
        }
        if args.len() == 3 && args[1] == "blocklist-set" {
            println!(
                "{}",
                crate::network::blocklist_set_json(&network_dir, &args[2])?
            );
            return Ok("");
        }
        if args.len() == 2 && args[1] == "privacy-get" {
            println!("{}", crate::network::privacy_get_json(&network_dir)?);
            return Ok("");
        }
        if args.len() == 3 && args[1] == "privacy-set" {
            println!(
                "{}",
                crate::network::privacy_set_json(&network_dir, &args[2])?
            );
            return Ok("");
        }
    }
    check(args.len() == 2)?;
    let cmd = args[1].as_str();
    let dir = base.join("runtime");
    let create = cmd == "serve";
    if cmd == "uninstall" && !base.try_exists()? {
        return Ok("stopped");
    }
    directory(&base, create)?;
    if cmd == "uninstall" && !dir.try_exists()? {
        return Ok("stopped");
    }
    directory(&dir, create)?;
    if cmd == "uninstall" {
        // A crashed process may have left a stale socket. Cleanup requires its lock.
        let _ = control(&dir, "halt");
        for _ in 0..25 {
            match cleanup(&dir, &base) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(20))
                }
                result => return result.map(|_| "stopped"),
            }
        }
        return Err(io::ErrorKind::TimedOut.into());
    }
    if create {
        serve(&dir, &module)?;
        return Ok("stopped");
    }
    control(&dir, cmd)
}

fn control(dir: &Path, cmd: &str) -> io::Result<&'static str> {
    let code = match cmd {
        #[cfg(feature = "network")]
        x if x.starts_with("net-")
            && x.len() < 80
            && x.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') =>
        {
            b'N'
        }
        x if x.starts_with("ui-")
            && x.len() < 80
            && x.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') =>
        {
            b'U'
        }
        "receive-png" => b'P',
        "receive-batch" => b'B',
        "receive-video" => b'V',
        x if x.strip_prefix("allow-").is_some_and(|id| {
            id.len() == media::ID_BYTES && id.bytes().all(|c| c.is_ascii_hexdigit())
        }) =>
        {
            b'!'
        }
        "status" => b'?',
        "visible" => b'v',
        "request" => b'r',
        "approve" => b'y',
        "stop" => b'x',
        "halt" => b'H',
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let path = dir.join("control.sock");
    #[cfg(feature = "network")]
    if cmd == "net-status" && !path.try_exists()? && path.symlink_metadata().is_err() {
        return Ok("net-stopped");
    }
    if !path.try_exists()?
        && path.symlink_metadata().is_err()
        && matches!(cmd, "status" | "visible" | "stop" | "halt")
    {
        return Ok("stopped");
    }
    verify(&path, 0o140600)?;
    let mut stream = UnixStream::connect(path)?;
    timeout(&stream)?;
    if code == b'U' || code == b'N' {
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut packet = [0; 81];
        packet[0] = code;
        packet[1..=cmd.len()].copy_from_slice(cmd.as_bytes());
        stream.write_all(&packet)?;
        let mut reply = String::new();
        stream.take(80).read_to_string(&mut reply)?;
        check(!reply.is_empty() && reply != "denied")?;
        println!("{reply}");
        return Ok("");
    }
    stream.write_all(&[code])?;
    if code == b'!' {
        stream.write_all(&cmd.as_bytes()[6..])?;
    }
    if matches!(code, b'P' | b'B' | b'V') {
        stream.set_read_timeout(Some(Duration::from_secs(70)))?;
        let mut header = [0; 4];
        stream.read_exact(&mut header)?;
        check(&header == b"AFB1")?;
        let mut stdout = io::stdout().lock();
        stdout.write_all(&header)?;
        stdout.flush()?;
        io::copy(&mut stream, &mut stdout)?;
        return Ok("");
    }
    let mut result = String::new();
    stream.take(64).read_to_string(&mut result)?;
    if code == b'v' && result.starts_with("ask-") && result.contains(':') {
        println!("{result}");
        return Ok("");
    }
    match result.as_str() {
        "idle" => Ok("idle"),
        "ui-pending" => Ok("ui-pending"),
        "ui-active" => Ok("ui-active"),
        "pending" => Ok("pending"),
        "authorized" => Ok("authorized"),
        "ask-png" => Ok("ask-png"),
        "ask-batch" => Ok("ask-batch"),
        "ask-video" => Ok("ask-video"),
        "capturing" => Ok("capturing"),
        "recording" => Ok("recording"),
        "stopped" => Ok("stopped"),
        _ => Err(io::ErrorKind::PermissionDenied.into()),
    }
}
