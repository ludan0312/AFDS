use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

const RETENTION_DAYS: i64 = 7;

/// Fixed-vocabulary status events. There is deliberately no API for arbitrary
/// strings, so identities, addresses, payloads, certificates and command input
/// cannot be logged through this type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    ServiceStarted,
    ListenerReady,
    ConfigReloaded,
    ConfigReloadRejected,
    ControlConnected,
    ControlDisconnected,
    AuthRejected,
    SessionPending,
    SessionApproved,
    SessionDenied,
    SessionStopped,
    ServiceStopping,
}

impl Event {
    const fn as_str(self) -> &'static str {
        match self {
            Self::ServiceStarted => "service_started",
            Self::ListenerReady => "listener_ready",
            Self::ConfigReloaded => "config_reloaded",
            Self::ConfigReloadRejected => "config_reload_rejected",
            Self::ControlConnected => "control_connected",
            Self::ControlDisconnected => "control_disconnected",
            Self::AuthRejected => "auth_rejected",
            Self::SessionPending => "session_pending",
            Self::SessionApproved => "session_approved",
            Self::SessionDenied => "session_denied",
            Self::SessionStopped => "session_stopped",
            Self::ServiceStopping => "service_stopping",
        }
    }
}

pub struct Logger {
    dir: PathBuf,
    inner: Mutex<OpenFile>,
}

struct OpenFile {
    day: i64,
    file: File,
}

impl Logger {
    pub fn open(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let metadata = fs::symlink_metadata(dir)?;
        if !metadata.file_type().is_dir() || metadata.file_type().is_symlink() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let now = now_seconds()?;
        let day = now.div_euclid(86_400);
        purge_expired(dir, day)?;
        let file = open_append(&log_path(dir, day))?;
        Ok(Self {
            dir: dir.to_path_buf(),
            inner: Mutex::new(OpenFile { day, file }),
        })
    }

    pub fn record(&self, event: Event) -> io::Result<()> {
        self.record_at(event, now_seconds()?)
    }

    fn record_at(&self, event: Event, now: i64) -> io::Result<()> {
        let day = now.div_euclid(86_400);
        let mut inner = self.inner.lock().map_err(|_| io::ErrorKind::Other)?;
        if inner.day != day {
            purge_expired(&self.dir, day)?;
            inner.file = open_append(&log_path(&self.dir, day))?;
            inner.day = day;
        }
        let seconds = now.rem_euclid(86_400);
        let line = format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z {}\n",
            day.year(),
            day.month(),
            day.day_of_month(),
            seconds / 3600,
            seconds % 3600 / 60,
            seconds % 60,
            event.as_str()
        );
        inner.file.write_all(line.as_bytes())?;
        inner.file.flush()
    }
}

fn open_append(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn log_path(dir: &Path, day: i64) -> PathBuf {
    dir.join(format!(
        "status-{:04}-{:02}-{:02}.log",
        day.year(),
        day.month(),
        day.day_of_month()
    ))
}

/// Keep today and the previous six UTC calendar days. Only files with the
/// service's exact status filename shape and regular-file type are removed.
pub fn purge_expired(dir: &Path, today: i64) -> io::Result<usize> {
    let cutoff = fmt_date(today - (RETENTION_DAYS - 1));
    let mut removed = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if !file_type.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(date) = name
            .strip_prefix("status-")
            .and_then(|v| v.strip_suffix(".log"))
        else {
            continue;
        };
        if is_iso_date(date) && date < cutoff.as_str() {
            fs::remove_file(entry.path())?;
            removed += 1;
        }
    }
    Ok(removed)
}

fn is_iso_date(value: &str) -> bool {
    value.len() == 10
        && value.as_bytes().iter().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                *b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

fn now_seconds() -> io::Result<i64> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| io::ErrorKind::InvalidData)?
        .as_secs();
    i64::try_from(seconds).map_err(|_| io::ErrorKind::InvalidData.into())
}

trait CivilDate {
    fn year(self) -> i64;
    fn month(self) -> i64;
    fn day_of_month(self) -> i64;
}

impl CivilDate for i64 {
    fn year(self) -> i64 {
        civil_from_days(self).0
    }
    fn month(self) -> i64 {
        civil_from_days(self).1
    }
    fn day_of_month(self) -> i64 {
        civil_from_days(self).2
    }
}

fn fmt_date(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Gregorian civil date from days since 1970-01-01 (Howard Hinnant's
/// proleptic algorithm, using Euclidean division for pre-epoch dates).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const DAY: i64 = 86_400;

    #[test]
    fn civil_calendar_matches_known_dates() {
        assert_eq!(fmt_date(0), "1970-01-01");
        assert_eq!(fmt_date(19_723), "2024-01-01");
        assert_eq!(fmt_date(20_810), "2026-12-23");
        assert_eq!(fmt_date(20_817), "2026-12-30");
        assert_eq!(fmt_date(-1), "1969-12-31");
    }

    #[test]
    fn retention_keeps_seven_calendar_days_and_ignores_other_files() {
        let dir = tempfile::tempdir().unwrap();
        let today = 20_810;
        for offset in [0, -1, -6] {
            fs::write(log_path(dir.path(), today + offset), b"keep").unwrap();
        }
        for offset in [-7, -8, -3650] {
            fs::write(log_path(dir.path(), today + offset), b"remove").unwrap();
        }
        fs::write(dir.path().join("notes.txt"), b"keep").unwrap();
        fs::write(dir.path().join("status-not-a-date.log"), b"keep").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            log_path(dir.path(), today - 3650),
            dir.path().join("status-2020-01-01.log"),
        )
        .unwrap();
        let removed = purge_expired(dir.path(), today).unwrap();
        assert_eq!(removed, 3);
        for offset in [0, -1, -6] {
            assert!(log_path(dir.path(), today + offset).exists());
        }
        assert!(dir.path().join("notes.txt").exists());
        assert!(dir.path().join("status-not-a-date.log").exists());
        #[cfg(unix)]
        assert!(
            dir.path()
                .join("status-2020-01-01.log")
                .symlink_metadata()
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn logger_writes_only_fixed_vocabulary() {
        let dir = tempfile::tempdir().unwrap();
        let logger = Logger::open(dir.path()).unwrap();
        let now = 20_810 * DAY + 3_600 + 2 * 60 + 5;
        logger.record_at(Event::SessionApproved, now).unwrap();
        logger.record_at(Event::SessionStopped, now + 1).unwrap();
        let text = fs::read_to_string(log_path(dir.path(), 20_810)).unwrap();
        assert_eq!(
            text,
            "2026-12-23T01:02:05Z session_approved\n2026-12-23T01:02:06Z session_stopped\n"
        );
        assert!(!text.contains("device-1"));
        assert!(!text.contains("synthetic.relay"));
    }
}
