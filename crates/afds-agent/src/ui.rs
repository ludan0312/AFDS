//! Local, foreground-only owner test. No action queue, no external target selection.
use crate::{local::check, media};
use std::{
    io,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

#[derive(PartialEq, Debug)]
struct Display {
    window: String,
    width: u32,
    height: u32,
}
impl Display {
    fn parse(dump: &str) -> io::Result<Self> {
        let lines: Vec<_> = dump.lines().map(str::trim).collect();
        let one = |prefix: &str| -> io::Result<&str> {
            let mut matching = lines.iter().filter(|s| s.starts_with(prefix));
            let value = matching.next().ok_or(io::ErrorKind::InvalidData)?;
            check(matching.next().is_none())?;
            Ok(value)
        };
        check(one("Display: mDisplayId=")?.split_whitespace().nth(1) == Some("mDisplayId=0"))?;
        let focus = one("mCurrentFocus=")?;
        let mut words = focus.split_whitespace();
        check(
            words
                .next()
                .is_some_and(|v| v.starts_with("mCurrentFocus=Window{"))
                && words.next() == Some("u0")
                && words.next().is_some_and(|v| {
                    v.starts_with("com.sukisu.ultra/com.sukisu.ultra.ui.webui.")
                        && v.ends_with("Activity}")
                })
                && words.next().is_none(),
        )?;
        check(one("mRotation=")?.split_whitespace().next() == Some("mRotation=0"))?;
        let size = one("init=")?
            .split_whitespace()
            .find_map(|x| x.strip_prefix("cur="))
            .and_then(|s| s.split_once('x'))
            .ok_or(io::ErrorKind::InvalidData)?;
        let dim = |v: &str| v.parse::<u32>().unwrap_or(0);
        let (width, height) = (dim(size.0), dim(size.1));
        check((480..=4096).contains(&width) && height > width && height <= 8192)?;
        Ok(Self {
            window: focus.to_string(),
            width,
            height,
        })
    }
    fn current(_module: &Path) -> io::Result<Self> {
        #[cfg(target_os = "android")]
        {
            let res = Command::new("/system/bin/dumpsys")
                .args(["-t", "1", "window", "displays"])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()?;
            check(res.status.success())?;
            Self::parse(&String::from_utf8_lossy(&res.stdout))
        }
        #[cfg(not(target_os = "android"))]
        Self::parse(&std::fs::read_to_string(_module.join("display.fixture"))?)
    }
}

#[derive(Clone, Copy)]
enum Action {
    Tap,
    Swipe,
    Left,
    Right,
}
impl Action {
    fn at(index: u8) -> Self {
        match index {
            0..=19 => Self::Tap,
            20..=39 => Self::Swipe,
            _ if index.is_multiple_of(2) => Self::Right,
            _ => Self::Left,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Tap => "tap",
            Self::Swipe => "swipe",
            Self::Left => "left",
            Self::Right => "right",
        }
    }
    fn args(self, d: &Display) -> Vec<String> {
        // The test surface is central. Coordinates are never supplied by a client.
        let x = |p: u32| (d.width * p / 100u32).to_string();
        let y = (d.height / 2).to_string();
        match self {
            Self::Tap => vec!["tap".into(), x(50), y],
            Self::Swipe => vec!["swipe".into(), x(35), y.clone(), x(65), y, "220".into()],
            Self::Left => vec!["keyevent".into(), "21".into()],
            Self::Right => vec!["keyevent".into(), "22".into()],
        }
    }
}

struct Session {
    display: Display,
    ticket: String,
    approved: bool,
    count: u8,
    deadline: Instant,
    expires: Instant,
    child: Option<Child>,
}
impl Drop for Session {
    fn drop(&mut self) {
        if let Some(c) = &mut self.child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

#[derive(Default)]
pub struct Pad {
    session: Option<Session>,
    done: u8,
}
impl Pad {
    pub fn busy(&self) -> bool {
        self.session.is_some()
    }
    pub fn state(&self) -> &'static str {
        match &self.session {
            Some(s) if s.approved => "ui-active",
            Some(_) => "ui-pending",
            None => "idle",
        }
    }
    pub fn report(&self) -> String {
        format!("{}-{}", self.state(), self.done)
    }
    pub fn expired(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| Instant::now() >= s.deadline || Instant::now() >= s.expires)
    }
    pub fn handle(&mut self, cmd: &str, module: &Path, visible: Instant) -> io::Result<String> {
        let now = Instant::now();
        check(now < visible && !self.expired())?;
        if cmd == "ui-begin" && !self.busy() {
            let display = Display::current(module)?;
            let ticket = media::ticket()?;
            let deadline = now + Duration::from_secs(45);
            self.done = 0;
            self.session = Some(Session {
                display,
                ticket: ticket.clone(),
                approved: false,
                count: 0,
                deadline,
                expires: deadline,
                child: None,
            });
            return Ok(format!("ready-{ticket}"));
        }
        let s = self
            .session
            .as_mut()
            .ok_or(io::ErrorKind::PermissionDenied)?;
        let action = Action::at(s.count);
        let step = format!("{}-{}-{}", s.ticket, s.count, action.name());
        if !s.approved {
            check(
                cmd == format!("ui-allow-{}", s.ticket) && Display::current(module)? == s.display,
            )?;
            s.approved = true;
            s.deadline = now + Duration::from_secs(120);
        } else if cmd == format!("ui-do-{step}") && s.child.is_none() {
            check(Display::current(module)? == s.display)?;
            #[cfg(target_os = "android")]
            let mut input = Command::new("/system/bin/input");
            #[cfg(not(target_os = "android"))]
            let mut input = Command::new(module.join("input.fixture"));
            input.args(action.args(&s.display)).stdout(Stdio::null());
            let dispatch = Instant::now();
            check(dispatch < s.expires && dispatch < s.deadline && dispatch < visible)?;
            s.child = Some(media::spawn(&mut input)?);
            s.expires = dispatch + Duration::from_secs(3);
            return Ok("sent".into());
        } else {
            check(cmd == format!("ui-ack-{step}"))?;
            let child = s.child.as_mut().ok_or(io::ErrorKind::PermissionDenied)?;
            let Some(status) = child.try_wait()? else {
                return Ok("busy".into());
            };
            check(status.success())?;
            s.child = None;
            s.count += 1;
            self.done = s.count;
            if s.count == 60 {
                self.session = None;
                return Ok("complete".into());
            }
        }
        s.ticket = media::ticket()?;
        s.expires = Instant::now() + Duration::from_secs(2);
        Ok(format!(
            "{}-{}-{}",
            s.ticket,
            s.count,
            Action::at(s.count).name()
        ))
    }
}
