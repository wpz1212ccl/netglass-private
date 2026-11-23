use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread::ThreadId;

use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::GetLocalTime;

pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
pub const KEEP_DAYS: u32 = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        }
    }
}

struct Sink {
    dir: PathBuf,
    file: Option<File>,
    day: String,
    bytes: u64,
    seq: u32,
    main: ThreadId,
}

static SINK: Mutex<Option<Sink>> = Mutex::new(None);

pub fn init(base: &Path) -> bool {
    let dir = base.join("logs");
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    prune(&dir);
    let mut guard = SINK.lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(Sink {
        dir: dir.clone(),
        file: None,
        day: String::new(),
        bytes: 0,
        seq: 0,
        main: std::thread::current().id(),
    });
    drop(guard);
    info(&format!("obs init dir={}", dir.display()));
    true
}

pub fn dir() -> Option<PathBuf> {
    SINK.lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|sink| sink.dir.clone())
}

pub fn log(level: Level, event: &str) {
    let now = local_now();
    let day = day_of(&now);
    let mut guard = SINK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(sink) = guard.as_mut() else {
        return;
    };
    let thread = thread_label(sink);
    let line = format_line(&now, level, &thread, event);
    if sink.write(&day, line.as_bytes()).is_err() {
        *guard = None;
    }
}

pub fn info(event: &str) {
    log(Level::Info, event);
}

pub fn warn(event: &str) {
    log(Level::Warn, event);
}

pub fn error(event: &str) {
    log(Level::Error, event);
}

pub fn install_panic_hook(app_version: &'static str, build_commit: &'static str) {
    std::panic::set_hook(Box::new(move |info| {
        let now = local_now();
        let thread = std::thread::current();
        let label = thread
            .name()
            .map_or_else(|| format!("{:?}", thread.id()), |n| n.to_string());
        let message = panic_message(info.payload());
        let location = info.location().map_or_else(
            || "unknown".to_string(),
            |l| format!("{}:{}:{}", l.file(), l.line(), l.column()),
        );
        let report = format!(
            "{} PANIC version={} commit={} thread={}\nmessage: {}\nlocation: {}\n\n{}\n",
            stamp(&now),
            app_version,
            build_commit,
            label,
            message,
            location,
            std::backtrace::Backtrace::force_capture()
        );
        let crash = match write_crash(&now, &report) {
            Some(path) => path.display().to_string(),
            None => "unavailable".to_string(),
        };
        log(
            Level::Error,
            &format!(
                "panic version={app_version} commit={build_commit} thread={label} message={message} location={location} crash={crash}"
            ),
        );
        std::process::abort();
    }));
}

impl Sink {
    fn write(&mut self, day: &str, line: &[u8]) -> std::io::Result<()> {
        self.ensure(day, line.len() as u64)?;
        let Some(file) = self.file.as_mut() else {
            return Ok(());
        };
        file.write_all(line)?;
        self.bytes += line.len() as u64;
        Ok(())
    }

    fn ensure(&mut self, day: &str, add: u64) -> std::io::Result<()> {
        if self.file.is_some() && self.day == day && self.bytes + add <= MAX_FILE_BYTES {
            return Ok(());
        }
        if self.file.is_some() && self.day == day {
            self.rotate(day)?;
        } else {
            self.open(day)?;
        }
        Ok(())
    }

    fn open(&mut self, day: &str) -> std::io::Result<()> {
        self.file = None;
        self.day = day.to_string();
        self.seq = 0;
        let path = self.dir.join(format!("{day}.log"));
        self.bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
        self.file = Some(OpenOptions::new().create(true).append(true).open(path)?);
        Ok(())
    }

    fn rotate(&mut self, day: &str) -> std::io::Result<()> {
        self.file = None;
        let current = self.dir.join(format!("{day}.log"));
        let mut seq = self.seq + 1;
        while self.dir.join(format!("{day}.{seq}.log")).exists() {
            seq += 1;
        }
        std::fs::rename(&current, self.dir.join(format!("{day}.{seq}.log")))?;
        self.seq = seq;
        self.bytes = 0;
        self.file = Some(OpenOptions::new().create(true).append(true).open(current)?);
        Ok(())
    }
}

fn prune(dir: &Path) {
    let now = local_now();
    let today = (
        i32::from(now.wYear),
        u32::from(now.wMonth),
        u32::from(now.wDay),
    );
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some(day) = file_day(name) else {
            continue;
        };
        if days_from_civil(today.0, today.1, today.2) - days_from_civil(day.0, day.1, day.2)
            > i64::from(KEEP_DAYS)
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn write_crash(now: &SYSTEMTIME, report: &str) -> Option<PathBuf> {
    let dir = dir().unwrap_or_else(|| std::env::temp_dir().join("netglass-logs"));
    std::fs::create_dir_all(&dir).ok()?;
    let name = format!(
        "crash-{:04}{:02}{:02}-{:02}{:02}{:02}.log",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    );
    let path = dir.join(name);
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .ok()?;
    file.write_all(report.as_bytes()).ok()?;
    let _ = file.sync_all();
    Some(path)
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        return (*message).to_string();
    }
    if let Some(message) = payload.downcast_ref::<String>() {
        return message.clone();
    }
    "non-string panic payload".to_string()
}

fn thread_label(sink: &Sink) -> String {
    let thread = std::thread::current();
    if thread.id() == sink.main {
        return "main".to_string();
    }
    thread
        .name()
        .map_or_else(|| format!("{:?}", thread.id()), |n| n.to_string())
}

fn local_now() -> SYSTEMTIME {
    unsafe { GetLocalTime() }
}

fn day_of(time: &SYSTEMTIME) -> String {
    format!("{:04}-{:02}-{:02}", time.wYear, time.wMonth, time.wDay)
}

fn stamp(time: &SYSTEMTIME) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        time.wYear,
        time.wMonth,
        time.wDay,
        time.wHour,
        time.wMinute,
        time.wSecond,
        time.wMilliseconds
    )
}

fn format_line(time: &SYSTEMTIME, level: Level, thread: &str, event: &str) -> String {
    format!(
        "{} {} thread={} {}\n",
        stamp(time),
        level.as_str(),
        thread,
        event
    )
}

fn file_day(name: &str) -> Option<(i32, u32, u32)> {
    if let Some(rest) = name.strip_prefix("crash-") {
        if rest.as_bytes().get(8) != Some(&b'-') || !rest.ends_with(".log") {
            return None;
        }
        return parse_compact(rest.get(0..8)?);
    }
    let date = name.get(0..10)?;
    if !log_tail_ok(name.get(10..)?) {
        return None;
    }
    let bytes = date.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let compact = format!("{}{}{}", date.get(0..4)?, date.get(5..7)?, date.get(8..10)?);
    parse_compact(&compact)
}

fn log_tail_ok(rest: &str) -> bool {
    let Some(rest) = rest.strip_prefix('.') else {
        return false;
    };
    if rest == "log" {
        return true;
    }
    match rest.split_once('.') {
        Some((seq, tail)) => {
            !seq.is_empty() && seq.bytes().all(|b| b.is_ascii_digit()) && tail == "log"
        }
        None => false,
    }
}

fn parse_compact(text: &str) -> Option<(i32, u32, u32)> {
    if text.len() != 8 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((
        text.get(0..4)?.parse().ok()?,
        text.get(4..6)?.parse().ok()?,
        text.get(6..8)?.parse().ok()?,
    ))
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = i64::from((month + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn temp(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("netglass-obs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        path
    }

    #[test]
    fn line_carries_timestamp_level_thread_and_event() {
        let time = SYSTEMTIME {
            wYear: 2026,
            wMonth: 11,
            wDayOfWeek: 0,
            wDay: 23,
            wHour: 9,
            wMinute: 5,
            wSecond: 7,
            wMilliseconds: 42,
        };
        let line = format_line(&time, Level::Warn, "probe", "probe state=failed");
        assert_eq!(
            line,
            "2026-11-23 09:05:07.042 WARN thread=probe probe state=failed\n"
        );
        let sink = Sink {
            dir: PathBuf::new(),
            file: None,
            day: String::new(),
            bytes: 0,
            seq: 0,
            main: std::thread::current().id(),
        };
        assert_eq!(thread_label(&sink), "main");
    }

    #[test]
    fn init_then_info_writes_todays_file() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = temp("line");
        assert!(init(&base));
        info("probe state=listening");
        let now = local_now();
        let file = base.join("logs").join(format!("{}.log", day_of(&now)));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains(" INFO thread="), "{text}");
        assert!(text.contains("probe state=listening"), "{text}");
        assert!(text.contains("obs init dir="), "{text}");
        let first = text.lines().next().unwrap();
        assert_eq!(first.as_bytes()[4], b'-');
        assert_eq!(first.as_bytes()[7], b'-');
        assert_eq!(first.as_bytes()[10], b' ');
        assert_eq!(first.as_bytes()[13], b':');
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn rotates_at_one_megabyte() {
        let base = temp("rotate");
        let dir = base.join("logs");
        std::fs::create_dir_all(&dir).unwrap();
        let mut sink = Sink {
            dir: dir.clone(),
            file: None,
            day: String::new(),
            bytes: 0,
            seq: 0,
            main: std::thread::current().id(),
        };
        let day = "2026-11-23";
        let line = format!("{}\n", "x".repeat(4096));
        for _ in 0..300 {
            sink.write(day, line.as_bytes()).unwrap();
        }
        let current = dir.join(format!("{day}.log"));
        let rotated = dir.join(format!("{day}.1.log"));
        assert!(rotated.exists(), "rotation must produce {day}.1.log");
        assert!(std::fs::metadata(&current).unwrap().len() <= MAX_FILE_BYTES);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn init_prunes_logs_older_than_keep_days() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = temp("prune");
        let dir = base.join("logs");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("2020-01-01.log"), "old").unwrap();
        std::fs::write(dir.join("2020-01-01.3.log"), "old").unwrap();
        std::fs::write(dir.join("crash-20200102-101010.log"), "old").unwrap();
        std::fs::write(dir.join("notes.txt"), "keep").unwrap();
        let now = local_now();
        let today = dir.join(format!("{}.log", day_of(&now)));
        std::fs::write(&today, "fresh").unwrap();

        assert!(init(&base));
        assert!(!dir.join("2020-01-01.log").exists());
        assert!(!dir.join("2020-01-01.3.log").exists());
        assert!(!dir.join("crash-20200102-101010.log").exists());
        assert!(dir.join("notes.txt").exists());
        assert!(today.exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn crash_report_is_written_with_header_and_backtrace_slot() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = temp("crash");
        assert!(init(&base));
        let now = local_now();
        let path = write_crash(&now, "PANIC version=0.1.0 thread=main\n").expect("crash file");
        assert!(path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("crash-"));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "PANIC version=0.1.0 thread=main\n"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn recognizes_own_log_names() {
        assert_eq!(file_day("2026-11-23.log"), Some((2026, 11, 23)));
        assert_eq!(file_day("2026-11-23.2.log"), Some((2026, 11, 23)));
        assert_eq!(file_day("crash-20261123-101010.log"), Some((2026, 11, 23)));
        assert_eq!(file_day("notes.txt"), None);
        assert_eq!(file_day("2026-11-23.txt"), None);
        assert_eq!(file_day("crash-2026.log"), None);
    }

    #[test]
    fn seven_day_window_boundary() {
        let today = (2026, 11, 23);
        let old = (2026, 11, 16);
        let edge = (2026, 11, 17);
        let gap = |day: (i32, u32, u32)| {
            days_from_civil(today.0, today.1, today.2) - days_from_civil(day.0, day.1, day.2)
        };
        assert_eq!(gap(old), 7);
        assert_eq!(gap(edge), 6);
        assert_eq!(days_from_civil(1970, 1, 1), 0);
    }
}
