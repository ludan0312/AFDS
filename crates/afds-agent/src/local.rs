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

fn check(valid: bool) -> io::Result<()> {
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

fn verify(path: &Path, mode: u32) -> io::Result<()> {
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
fn lock_exclusive(file: &fs::File) -> io::Result<()> {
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
    let result = (|| -> io::Result<()> {
        while enabled(module)? {
            let now = Instant::now();
            if state != "idle" && (now >= deadline || now >= visible) {
                break;
            }
            let (mut conn, _) = match listener.accept() {
                Ok(c) => c,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(40));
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
            if state != "idle" && (now >= deadline || now >= visible) {
                break;
            }
            let answer = match buf[0] {
                b'?' => state,
                b'v' => {
                    visible = now + Duration::from_secs(4);
                    state
                }
                b'r' if state == "idle" => {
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
                b'x' => "stopped",
                _ => "denied",
            };
            if conn.write_all(answer.as_bytes()).is_err() || answer == "stopped" {
                break;
            }
        }
        Ok(())
    })();
    drop(listener);
    fs::remove_file(path)?;
    result
}

fn cleanup(dir: &Path, base: &Path) -> io::Result<()> {
    let lock = dir.join("agent.lock");
    if lock.try_exists()? {
        verify(&lock, 0o100600)?;
        let file = OpenOptions::new().write(true).open(&lock)?;
        lock_exclusive(&file)?;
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
    check(args.len() == 2)?;
    let cmd = args[1].as_str();
    let (base, module) = paths()?;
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
        let _ = control(&dir, "stop");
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
        "status" => b'?',
        "visible" => b'v',
        "request" => b'r',
        "approve" => b'y',
        "stop" => b'x',
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let path = dir.join("control.sock");
    if !path.try_exists()?
        && path.symlink_metadata().is_err()
        && matches!(cmd, "status" | "visible" | "stop")
    {
        return Ok("stopped");
    }
    verify(&path, 0o140600)?;
    let mut stream = UnixStream::connect(path)?;
    timeout(&stream)?;
    stream.write_all(&[code])?;
    let mut result = String::new();
    stream.take(16).read_to_string(&mut result)?;
    match result.as_str() {
        "idle" => Ok("idle"),
        "pending" => Ok("pending"),
        "authorized" => Ok("authorized"),
        "stopped" => Ok("stopped"),
        _ => Err(io::ErrorKind::PermissionDenied.into()),
    }
}
