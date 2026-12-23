//! One foreground-only media job. No user supplied executables, paths or options.
use super::local::{check, verify};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::fd::OwnedFd,
    os::unix::{fs::OpenOptionsExt, net::UnixStream, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const FIFO: &str = "video.fifo";
const NONBLOCK: i32 = 0o4000; // Linux / Android arm64
pub const ID_BYTES: usize = 32;

trait RandomProvider {
    fn fill(&self, out: &mut [u8]) -> io::Result<()>;
}
struct OsRandom;
pub fn ticket() -> io::Result<String> {
    let mut random = [0; 16];
    OsRandom.fill(&mut random)?;
    Ok(format!("{:032x}", u128::from_be_bytes(random)))
}
impl RandomProvider for OsRandom {
    fn fill(&self, out: &mut [u8]) -> io::Result<()> {
        File::open("/dev/urandom")?.read_exact(out)
    }
}

pub fn clear_fifo(dir: &Path) -> io::Result<()> {
    let path = dir.join(FIFO);
    if path.symlink_metadata().is_ok() {
        verify(&path, 0o10600)?;
        fs::remove_file(path)?;
    }
    Ok(())
}

#[allow(unsafe_code)]
fn fifo(dir: &Path) -> io::Result<File> {
    use std::ffi::CString;
    unsafe extern "C" {
        fn mkfifo(name: *const std::ffi::c_char, mode: u32) -> i32;
    }
    let path = dir.join(FIFO);
    let name = CString::new(path.as_os_str().as_encoded_bytes())?;
    // SAFETY: name is NUL terminated and alive for this synchronous call.
    if unsafe { mkfifo(name.as_ptr(), 0o600) } != 0 {
        return Err(io::Error::last_os_error());
    }
    verify(&path, 0o10600)?;
    OpenOptions::new()
        .read(true)
        .custom_flags(NONBLOCK)
        .open(path)
}

#[allow(unsafe_code)]
pub(super) fn spawn(cmd: &mut Command) -> io::Result<Child> {
    unsafe extern "C" {
        fn prctl(option: i32, ...) -> i32;
        fn getppid() -> i32;
    }
    let owner = std::process::id() as i32;
    // SAFETY: only system calls between fork and exec. Recheck parent to close fork race.
    unsafe {
        cmd.pre_exec(move || {
            if prctl(1, 9usize, 0usize, 0usize, 0usize) != 0 || getppid() != owner {
                return Err(io::Error::from_raw_os_error(1));
            }
            Ok(())
        });
    }
    cmd.stdin(Stdio::null()).stderr(Stdio::null()).spawn()
}

struct Producer {
    child: Child,
    source: Box<dyn Read>,
    total: usize,
    prefix: Vec<u8>,
    started: Instant,
}
impl Drop for Producer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Producer {
    fn launch(dir: &Path, video: bool) -> io::Result<Self> {
        let name = if video { "screenrecord" } else { "screencap" };
        #[cfg(target_os = "android")]
        let executable = Path::new("/system/bin").join(name);
        #[cfg(not(target_os = "android"))]
        let executable = dir.join("../../module").join(name);
        let mut cmd = Command::new(executable);
        let source: Box<dyn Read> = if video {
            let reader = fifo(dir)?;
            cmd.args([
                "--output-format=h264",
                "--size",
                "600x1304",
                "--bit-rate",
                "4000000",
                "--time-limit",
                "60",
            ])
            .arg(dir.join(FIFO))
            .stdout(Stdio::null());
            Box::new(reader)
        } else {
            let (reader, writer) = UnixStream::pair()?;
            reader.set_nonblocking(true)?;
            cmd.arg("-p").stdout(Stdio::from(OwnedFd::from(writer)));
            Box::new(reader)
        };
        let started = Instant::now();
        let child = spawn(&mut cmd)?;
        Ok(Self {
            child,
            source,
            total: 0,
            prefix: Vec::new(),
            started,
        })
    }
}

pub struct Job {
    dir: PathBuf,
    peer: UnixStream,
    id: String,
    video: bool,
    remaining: u8,
    producer: Option<Producer>,
    out: Vec<u8>,
    offset: usize,
    blocked: Option<Instant>,
    deadline: Instant,
    started: bool,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.producer.take();
        if self.video && self.started {
            let _ = clear_fifo(&self.dir);
        }
    }
}

impl Job {
    pub fn pending(dir: &Path, peer: UnixStream, op: u8) -> io::Result<Self> {
        peer.set_nonblocking(true)?;
        Ok(Self {
            dir: dir.into(),
            peer,
            id: ticket()?,
            video: op == b'V',
            remaining: if op == b'B' { 30 } else { 1 },
            producer: None,
            out: Vec::with_capacity(65540),
            offset: 0,
            blocked: None,
            deadline: Instant::now() + Duration::from_secs(60),
            started: false,
        })
    }
    pub fn state(&self) -> &'static str {
        match (self.started, self.video, self.remaining > 1) {
            (false, true, _) => "ask-video",
            (false, false, true) => "ask-batch",
            (false, false, false) => "ask-png",
            (true, true, _) => "recording",
            (true, false, _) => "capturing",
        }
    }
    pub fn prompt(&self) -> String {
        if self.started {
            self.state().into()
        } else {
            format!("{}:{}", self.state(), self.id)
        }
    }
    pub fn approve(&mut self, token: &[u8]) -> io::Result<()> {
        check(!self.started && token == self.id.as_bytes() && Instant::now() < self.deadline)?;
        self.started = true;
        self.deadline = Instant::now() + Duration::from_secs(if self.video { 65 } else { 45 });
        self.out.extend_from_slice(b"AFB1");
        Ok(())
    }
    // One bounded I/O step per loop, allowing stop and visibility checks between chunks.
    pub fn tick(&mut self) -> io::Result<bool> {
        check(Instant::now() < self.deadline)?;
        match self.peer.read(&mut [0]) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            _ => return Err(io::ErrorKind::ConnectionAborted.into()),
        }
        if !self.started {
            return Ok(false);
        }
        if self.offset < self.out.len() {
            match self.peer.write(&self.out[self.offset..]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => self.offset += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e),
            }
            if self.offset < self.out.len() {
                check(
                    self.blocked.get_or_insert_with(Instant::now).elapsed()
                        < Duration::from_secs(1),
                )?;
                return Ok(false);
            }
            self.out.clear();
            self.offset = 0;
            self.blocked = None;
        }
        if self.remaining == 0 {
            return Ok(true);
        }
        if self.producer.is_none() {
            self.producer = Some(Producer::launch(&self.dir, self.video)?);
        }
        let p = self.producer.as_mut().unwrap();
        if !self.video {
            check(p.started.elapsed() < Duration::from_secs(5))?;
        }
        // Observe process exit BEFORE read: drain buffered data even after exit.
        let exit = p.child.try_wait()?;
        let mut buf = [0u8; 65536];
        let n = match p.source.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => 0,
            Err(e) => return Err(e),
        };
        if n > 0 {
            p.total += n;
            check(p.total <= if self.video { 96 << 20 } else { 24 << 20 })?;
            if p.prefix.len() < 8 {
                p.prefix.extend_from_slice(&buf[..n]);
                if p.prefix.len() < 8 {
                    return Ok(false);
                }
                let head = p.prefix.as_slice();
                check(if self.video {
                    head.starts_with(&[0, 0, 0, 1]) || head.starts_with(&[0, 0, 1])
                } else {
                    head.starts_with(b"\x89PNG\r\n\x1a\n")
                })?;
                self.out
                    .extend_from_slice(&(head.len() as u32).to_be_bytes());
                self.out.extend_from_slice(head);
                p.prefix.truncate(8);
            } else {
                self.out.extend_from_slice(&(n as u32).to_be_bytes());
                self.out.extend_from_slice(&buf[..n]);
            }
        } else if let Some(status) = exit {
            check(status.success() && p.prefix.len() == 8)?;
            if self.video {
                check(p.started.elapsed() >= Duration::from_secs(59))?;
            }
            self.producer.take();
            if self.video {
                clear_fifo(&self.dir)?;
            }
            self.remaining -= 1;
            self.out.extend_from_slice(&0u32.to_be_bytes());
            if self.remaining == 0 {
                self.out.extend_from_slice(&u32::MAX.to_be_bytes());
            }
        }
        Ok(false)
    }
}
