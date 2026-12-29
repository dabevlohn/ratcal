use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Local, NaiveDateTime};

use crate::config;
use crate::db::Db;
use crate::i18n::{self, Key};
use crate::model::Event;
use crate::note;
use crate::notes;
use crate::notify_time;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    apts: Option<(SystemTime, u64)>,
    notes: Option<(SystemTime, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FireKey {
    event_id: String,
    occurrence_start: NaiveDateTime,
}

#[derive(Debug, Clone)]
struct Pending {
    key: FireKey,
    fire_at: DateTime<Local>,
    notify_secs: i64,
    notification: Notification,
    order: (usize, NaiveDateTime),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Reminder {
    offset_secs: i64,
    body: String,
}

struct Worker {
    db_path: PathBuf,
    command: String,
    events: Vec<Event>,
    /// Notification offset and note body for each event, indexed like `events`.
    reminders: Vec<Option<Reminder>>,
    fired: HashMap<FireKey, i64>,
    snapshot: Snapshot,
}

fn file_stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    Some((modified, meta.len()))
}

fn snapshot_for(db_path: &Path) -> Snapshot {
    Snapshot {
        apts: file_stamp(db_path),
        notes: file_stamp(&notes::notes_dir(db_path)),
    }
}

impl Worker {
    fn new(db_path: &Path, command: String) -> Result<Self> {
        let snapshot = snapshot_for(db_path);
        let db = Db::open(db_path)?;
        let events = db.events().to_vec();
        let reminders = events
            .iter()
            .map(|event| load_reminder(db_path, event))
            .collect();
        Ok(Self {
            db_path: db_path.to_path_buf(),
            command,
            events,
            reminders,
            fired: HashMap::new(),
            snapshot,
        })
    }

    fn reload(&mut self) -> Result<()> {
        let db = Db::open(&self.db_path)?;
        let events = db.events().to_vec();
        let reminders = events
            .iter()
            .map(|event| load_reminder(&self.db_path, event))
            .collect();
        self.events = events;
        self.reminders = reminders;
        Ok(())
    }

    fn maybe_reload(&mut self) {
        let current = snapshot_for(&self.db_path);
        if current == self.snapshot {
            return;
        }
        self.snapshot = current;
        if self.reload().is_err() {
            // Keep the last good schedule until the next complete write.
        }
    }

    fn pending(&self, now: DateTime<Local>) -> Vec<Pending> {
        let from = now.date_naive();
        let to = (now + chrono::Duration::hours(24)).date_naive();
        let mut entries = Vec::new();
        for (index, event) in self.events.iter().enumerate() {
            let Some(reminder) = self.reminders.get(index).cloned().flatten() else {
                continue;
            };
            let notify_secs = reminder.offset_secs;
            let event_id = event_identity(event, index);
            let starts: Vec<NaiveDateTime> = if event.recurrence.is_some() {
                crate::recurrence::occurrence_dates(event, from, to)
                    .into_iter()
                    .map(|date| event.occurrence_start(date))
                    .collect()
            } else {
                vec![event.start]
            };
            for start in starts {
                let Some(start_dt) = crate::model::local_epoch(start) else {
                    continue;
                };
                let Some(fire_at) =
                    start_dt.checked_sub_signed(chrono::Duration::seconds(notify_secs))
                else {
                    continue;
                };
                if fire_at < now - chrono::Duration::seconds(60) {
                    continue;
                }
                entries.push(Pending {
                    key: FireKey {
                        event_id: event_id.clone(),
                        occurrence_start: start,
                    },
                    fire_at,
                    notify_secs,
                    notification: Notification::new(event, start, &reminder.body),
                    order: (index, start),
                });
            }
        }
        entries.sort_by(|a, b| {
            (a.fire_at, a.order)
                .cmp(&(b.fire_at, b.order))
                .then_with(|| a.key.event_id.cmp(&b.key.event_id))
        });
        entries
    }

    fn tick(&mut self, now: DateTime<Local>) -> Option<Duration> {
        self.maybe_reload();
        let pending = self.pending(now);
        let current: HashMap<&FireKey, i64> = pending
            .iter()
            .map(|entry| (&entry.key, entry.notify_secs))
            .collect();
        self.fired
            .retain(|key, notify_secs| current.get(key) == Some(notify_secs));

        let mut next_fire: Option<DateTime<Local>> = None;
        let stale_before = now - chrono::Duration::seconds(60);
        for entry in &pending {
            if entry.fire_at > now {
                next_fire = Some(match next_fire {
                    Some(current) => current.min(entry.fire_at),
                    None => entry.fire_at,
                });
                continue;
            }
            if entry.fire_at < stale_before
                || self.fired.get(&entry.key) == Some(&entry.notify_secs)
            {
                continue;
            }
            self.fired.insert(entry.key.clone(), entry.notify_secs);
            run_command(&self.command, &entry.notification);
        }
        next_fire.map(|at| {
            let wait = (at - now).to_std().unwrap_or_default();
            wait.min(Duration::from_secs(1))
        })
    }

    fn run(&mut self) {
        loop {
            let now = Local::now();
            let wait = self
                .tick(now)
                .unwrap_or(Duration::from_secs(1))
                .min(Duration::from_secs(1));
            std::thread::park_timeout(wait);
        }
    }

    #[cfg(test)]
    fn run_until(&mut self, stop: &std::sync::atomic::AtomicBool, deadline: DateTime<Local>) {
        while !stop.load(std::sync::atomic::Ordering::Relaxed) && Local::now() < deadline {
            let now = Local::now();
            let wait = self
                .tick(now)
                .unwrap_or(Duration::from_secs(1))
                .min(Duration::from_secs(1));
            let remaining = deadline - Local::now();
            let wait = wait.min(remaining.to_std().unwrap_or_default());
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            std::thread::park_timeout(wait);
        }
    }
}

/// Test-only harness exposing the worker loop with an explicit clock.
#[doc(hidden)]
#[allow(dead_code)]
pub struct WorkerHarness {
    inner: Worker,
}

#[allow(dead_code)]
impl WorkerHarness {
    pub fn new(db_path: &Path, command: String) -> Result<Self> {
        Ok(Self {
            inner: Worker::new(db_path, command)?,
        })
    }

    pub fn tick_at(&mut self, now: DateTime<Local>) -> Option<Duration> {
        self.inner.tick(now)
    }

    pub fn reload_now(&mut self) -> Result<()> {
        self.inner.reload()?;
        self.inner.snapshot = snapshot_for(&self.inner.db_path);
        Ok(())
    }
}

fn event_identity(event: &Event, index: usize) -> String {
    if let Some(uid) = &event.uid {
        return format!("uid:{uid}");
    }
    if let Some(token) = notes::event_note_id(event) {
        return format!("note:{token}");
    }
    let end = crate::model::add_seconds(event.start, event.duration_secs);
    format!(
        "fallback:{}|{}|{}|{}",
        event.start, end, event.summary, index
    )
}

fn load_reminder(db_path: &Path, event: &Event) -> Option<Reminder> {
    let bytes = notes::load_note(&notes::notes_dir(db_path), event).ok()??;
    let text = String::from_utf8_lossy(&bytes);
    let parts = note::parse_note(&text);
    let offset = notify_time::parse_offset(parts.notify.as_deref()?).ok()?;
    let offset_secs = i64::try_from(offset.as_secs()).ok()?;
    Some(Reminder {
        offset_secs,
        body: parts.body,
    })
}

#[derive(Debug, Clone)]
struct Notification {
    title: String,
    start_iso: String,
    body: String,
    message: String,
}

impl Notification {
    fn new(event: &Event, start: NaiveDateTime, body: &str) -> Self {
        let truncated_body: String = body.chars().take(200).collect();
        let start_time = start.format("%H:%M");
        let mut message = format!("{start_time} {}", event.summary);
        if !truncated_body.is_empty() {
            message.push('\n');
            message.push_str(&truncated_body);
        }
        Self {
            title: event.summary.clone(),
            start_iso: start.format("%Y-%m-%dT%H:%M:%S").to_string(),
            body: truncated_body,
            message,
        }
    }
}

fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn render_command(command: &str, message: &str) -> String {
    let quoted = shell_single_quote(message);
    let mut out = String::with_capacity(command.len() + quoted.len());
    let mut rest = command;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let candidate = &rest[open..];
        if let Some(after) = candidate.strip_prefix("{}") {
            out.push_str(&quoted);
            rest = after;
        } else if let Some(after) = candidate.strip_prefix("{message}") {
            out.push_str(&quoted);
            rest = after;
        } else {
            out.push('{');
            rest = &candidate[1..];
        }
    }
    out.push_str(rest);
    out
}

fn run_command(command: &str, notification: &Notification) {
    if command.trim().is_empty() {
        return;
    }
    let rendered = render_command(command, &notification.message);
    let mut cmd = std::process::Command::new("sh");
    cmd.arg("-c")
        .arg(rendered)
        .env("NOTIFY_MESSAGE", &notification.message)
        .env("EVENT_TITLE", &notification.title)
        .env("EVENT_START", &notification.start_iso)
        .env("EVENT_NOTE", &notification.body)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    if let Ok(mut child) = cmd.spawn() {
        let _ = std::thread::Builder::new()
            .name("notify-wait".into())
            .spawn(move || {
                let _ = child.wait();
            });
    }
}

pub fn worker_lock_path(db_path: &Path) -> PathBuf {
    db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("worker.lock")
}

#[cfg(unix)]
mod platform {
    use std::fs::{File, OpenOptions};
    use std::io::{self, Read, Seek, SeekFrom, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;

    pub fn open_lock(path: &std::path::Path) -> io::Result<File> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)
    }

    pub fn try_lock(file: &File) -> io::Result<bool> {
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc == 0 {
            return Ok(true);
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::WouldBlock {
            Ok(false)
        } else {
            Err(err)
        }
    }

    pub fn unlock(file: &File) {
        unsafe {
            libc::flock(file.as_raw_fd(), libc::LOCK_UN);
        }
    }

    pub fn write_pid(file: &File, pid: u32) -> io::Result<()> {
        let mut file_ref = file;
        file_ref.set_len(0)?;
        file_ref.seek(SeekFrom::Start(0))?;
        write!(file_ref, "{pid}")?;
        file_ref.sync_all()
    }

    pub fn read_pid(file: &File) -> io::Result<Option<u32>> {
        let mut file_ref = file;
        file_ref.seek(SeekFrom::Start(0))?;
        let mut text = String::new();
        file_ref.read_to_string(&mut text)?;
        Ok(text.trim().parse::<u32>().ok())
    }

    pub fn send_term(pid: u32) -> io::Result<()> {
        let rc = unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
        if rc == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

#[cfg(unix)]
struct WorkerLock {
    _file: std::fs::File,
}

#[cfg(unix)]
fn acquire_worker_lock(path: &Path) -> Result<Option<WorkerLock>> {
    let file = platform::open_lock(path)
        .with_context(|| format!("could not open lock file {}", path.display()))?;
    if !platform::try_lock(&file)? {
        return Ok(None);
    }
    platform::write_pid(&file, std::process::id())?;
    Ok(Some(WorkerLock { _file: file }))
}

#[cfg(unix)]
pub fn run_worker() -> Result<()> {
    let config_path = config::default_config_path()?;
    if !config_path.exists() {
        config::create_template(&config_path)?;
        bail!(
            "{}",
            i18n::trf(
                i18n::current(),
                Key::ConfigCreated,
                &[&config_path.display().to_string()]
            )
        );
    }
    let cfg = config::load_from(&config_path)?;
    let command = cfg.notify_command;
    if command.trim().is_empty() {
        println!(
            "{}",
            i18n::trf(
                i18n::current(),
                Key::WorkerDisabled,
                &[&config_path.display().to_string()]
            )
        );
        return Ok(());
    }
    let db_path = Db::default_path()?;
    let lock_path = worker_lock_path(&db_path);
    let handle = std::thread::Builder::new()
        .name("notify-worker".into())
        .spawn(move || -> Result<()> {
            let Some(_lock) = acquire_worker_lock(&lock_path)? else {
                return Ok(());
            };
            let mut worker = Worker::new(&db_path, command)?;
            worker.run();
            Ok(())
        })?;
    match handle.join() {
        Ok(result) => result,
        Err(_) => bail!("worker thread panicked"),
    }
}

#[cfg(not(unix))]
pub fn run_worker() -> Result<()> {
    Ok(())
}

#[cfg(unix)]
pub fn stop_worker() -> Result<()> {
    let db_path = Db::default_path()?;
    let lock_path = worker_lock_path(&db_path);
    if !lock_path.exists() {
        println!("{}", i18n::tr(i18n::current(), Key::WorkerNotRunning));
        return Ok(());
    }
    let file = platform::open_lock(&lock_path)
        .with_context(|| format!("could not open lock file {}", lock_path.display()))?;
    if platform::try_lock(&file)? {
        platform::unlock(&file);
        println!("{}", i18n::tr(i18n::current(), Key::WorkerNotRunning));
        return Ok(());
    }
    let mut pid = None;
    for _ in 0..20 {
        if let Some(value) = platform::read_pid(&file)? {
            pid = Some(value);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let Some(pid) = pid else {
        bail!(
            "{}",
            i18n::trf(
                i18n::current(),
                Key::WorkerStopFailed,
                &["worker pid is unavailable"]
            )
        );
    };
    if let Err(err) = platform::send_term(pid) {
        if err.kind() == std::io::ErrorKind::NotFound || err.raw_os_error() == Some(libc::ESRCH) {
            println!("{}", i18n::tr(i18n::current(), Key::WorkerNotRunning));
            return Ok(());
        }
        bail!(
            "{}",
            i18n::trf(i18n::current(), Key::WorkerStopFailed, &[&err.to_string()])
        );
    }
    for _ in 0..100 {
        if platform::try_lock(&file)? {
            platform::unlock(&file);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    println!(
        "{}",
        i18n::trf(i18n::current(), Key::WorkerStopped, &[&pid.to_string()])
    );
    Ok(())
}

#[cfg(not(unix))]
pub fn stop_worker() -> Result<()> {
    Ok(())
}

#[cfg(unix)]
pub fn ensure_running(command: &str) -> Result<()> {
    if command.trim().is_empty() {
        return Ok(());
    }
    let db_path = Db::default_path()?;
    let lock_path = worker_lock_path(&db_path);
    let file = platform::open_lock(&lock_path)
        .with_context(|| format!("could not open lock file {}", lock_path.display()))?;
    if !platform::try_lock(&file)? {
        return Ok(());
    }
    // Release the probe before spawning; the worker takes the real lock.
    platform::unlock(&file);
    drop(file);

    let exe = std::env::current_exe()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--worker")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    drop(cmd.spawn()?);
    Ok(())
}

#[cfg(not(unix))]
pub fn ensure_running(_command: &str) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Event;
    use chrono::{TimeZone, Timelike};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_ID: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "calendar-worker-test-{}-{}-{}",
            name,
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn marker_command(marker: &Path) -> String {
        format!("printf x >> '{}'", marker.display())
    }

    fn poll_len(path: &Path, expected: usize, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let len = std::fs::read(path).map(|b| b.len()).unwrap_or(0);
            if len >= expected {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn loads_notification_offset_from_note() {
        let dir = temp_dir("parse");
        let db_path = dir.join("apts");
        let mut db = Db::open(&db_path).unwrap();
        let start = chrono::NaiveDate::from_ymd_opt(2026, 12, 24)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        let mut event = Event::timed_with_duration(start, 3600, "Event");
        notes::save_note(&notes::notes_dir(&db_path), &mut event, b"!15m\nBody").unwrap();
        db.add(event).unwrap();
        let worker = Worker::new(&db_path, String::new()).unwrap();
        assert_eq!(
            worker.reminders,
            vec![Some(Reminder {
                offset_secs: 900,
                body: "Body".into()
            })]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fires_once_at_zero_offset_and_does_not_refire() {
        let dir = temp_dir("once");
        let marker = dir.join("marker");
        let now = chrono::Local
            .with_ymd_and_hms(2026, 12, 24, 10, 0, 0)
            .unwrap();
        let event = Event::timed_with_duration(now.naive_local(), 3600, "Now");
        let mut worker = Worker {
            db_path: dir.join("apts"),
            command: marker_command(&marker),
            events: vec![event],
            reminders: vec![Some(Reminder {
                offset_secs: 0,
                body: String::new(),
            })],
            fired: HashMap::new(),
            snapshot: Snapshot {
                apts: None,
                notes: None,
            },
        };
        worker.tick(now);
        assert!(
            poll_len(&marker, 1, Duration::from_secs(2)),
            "zero-offset notification did not fire"
        );
        worker.tick(now + chrono::Duration::seconds(1));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(std::fs::read(&marker).unwrap(), b"x");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn running_worker_picks_up_new_events_and_does_not_refire_on_edit() {
        let dir = temp_dir("reload");
        let db_path = dir.join("apts");
        let marker = dir.join("marker");
        let command = marker_command(&marker);
        let db_path_worker = db_path.clone();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_worker = std::sync::Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            let mut worker = Worker::new(&db_path_worker, command).unwrap();
            worker.run_until(&stop_worker, Local::now() + chrono::Duration::seconds(30));
        });
        std::thread::sleep(Duration::from_millis(100));

        let now = Local::now().naive_local();
        let start = now.date().and_hms_opt(now.hour(), now.minute(), 0).unwrap();
        let notes_dir = notes::notes_dir(&db_path);
        let mut db = Db::open(&db_path).unwrap();
        let mut first = Event::timed_with_duration(start, 3600, "First");
        notes::save_note(&notes_dir, &mut first, b"!0m\none").unwrap();
        db.add(first).unwrap();
        assert!(
            poll_len(&marker, 1, Duration::from_secs(3)),
            "first event was not picked up"
        );

        let now = Local::now().naive_local();
        let start2 = now.date().and_hms_opt(now.hour(), now.minute(), 0).unwrap();
        let mut second = Event::timed_with_duration(start2, 3600, "Second");
        notes::save_note(&notes_dir, &mut second, b"!0m\ntwo").unwrap();
        db.add(second).unwrap();
        assert!(
            poll_len(&marker, 2, Duration::from_secs(3)),
            "second event was not picked up"
        );

        let mut edited = db.events()[0].clone();
        edited.summary = "First edited".into();
        db.update(0, edited).unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(std::fs::read(&marker).unwrap(), b"xx");
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        handle.thread().unpark();
        let _ = handle.join();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn notification_payload_contains_start_title_and_truncated_body() {
        let dir = temp_dir("payload");
        let start = chrono::NaiveDate::from_ymd_opt(2026, 12, 24)
            .unwrap()
            .and_hms_opt(9, 5, 0)
            .unwrap();
        let event = Event::timed_with_duration(start, 3600, "Sprint review");
        let long_body: String = "ж".repeat(500);
        let notification = Notification::new(&event, start, &long_body);
        assert_eq!(notification.body.chars().count(), 200);
        assert_eq!(notification.start_iso, "2026-12-24T09:05:00");
        assert_eq!(
            notification.message,
            format!("09:05 Sprint review\n{}", "ж".repeat(200))
        );
        let short = Notification::new(&event, start, "line1\nline2");
        assert_eq!(short.message, "09:05 Sprint review\nline1\nline2");
        let no_body = Notification::new(&event, start, "");
        assert_eq!(no_body.message, "09:05 Sprint review");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fired_command_receives_message_and_environment_variables() {
        let dir = temp_dir("env");
        let db_path = dir.join("apts");
        let output = dir.join("captured");
        let start = chrono::NaiveDate::from_ymd_opt(2026, 12, 24)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        let mut event = Event::timed_with_duration(start, 3600, "Sprint review");
        let body: String = "x".repeat(500);
        notes::save_note(
            &notes::notes_dir(&db_path),
            &mut event,
            format!("!0m\n{body}").as_bytes(),
        )
        .unwrap();
        let mut db = Db::open(&db_path).unwrap();
        db.add(event).unwrap();
        let command = format!(
            r#"printf '%s\n--\n%s\n--\n%s\n--\n%s\n--\n%s' "$NOTIFY_MESSAGE" "$EVENT_TITLE" "$EVENT_START" "$EVENT_NOTE" {{}} > '{}'"#,
            output.display()
        );
        let mut worker = Worker::new(&db_path, command).unwrap();
        let now = Local.with_ymd_and_hms(2026, 12, 24, 10, 0, 0).unwrap();
        worker.tick(now);
        let expected_body = "x".repeat(200);
        let expected = format!(
            "10:00 Sprint review\n{expected_body}\n--\nSprint review\n--\n2026-12-24T10:00:00\n--\n{expected_body}\n--\n10:00 Sprint review\n{expected_body}"
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            if let Ok(text) = std::fs::read_to_string(&output)
                && text == expected
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "captured: {:?}",
                std::fs::read_to_string(&output)
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn placeholders_expand_once_without_rescanning_message() {
        let message = "A {message} {} B";
        let quoted = shell_single_quote(message);
        assert_eq!(
            render_command("echo {message} {}", message),
            format!("echo {quoted} {quoted}")
        );
        assert_eq!(
            render_command("echo {other} {}", message),
            format!("echo {{other}} {quoted}")
        );
        assert_eq!(
            render_command("echo {message}", message),
            format!("echo {quoted}")
        );
    }

    #[test]
    fn event_text_is_quoted_when_substituted_into_command() {
        let dir = temp_dir("injection");
        let db_path = dir.join("apts");
        let marker = dir.join("pwned");
        let summary = format!("a'; touch '{}'; echo '", marker.display());
        let start = chrono::NaiveDate::from_ymd_opt(2026, 12, 24)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        let event = Event::timed_with_duration(start, 3600, &summary);
        let command = format!("printf '%s' {{}} > '{}'", dir.join("captured").display());
        let mut worker = Worker {
            db_path,
            command,
            events: vec![event],
            reminders: vec![Some(Reminder {
                offset_secs: 0,
                body: String::new(),
            })],
            fired: HashMap::new(),
            snapshot: Snapshot {
                apts: None,
                notes: None,
            },
        };
        let now = Local.with_ymd_and_hms(2026, 12, 24, 10, 0, 0).unwrap();
        worker.tick(now);
        let captured = dir.join("captured");
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !captured.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!marker.exists(), "shell injection created the marker file");
        assert_eq!(
            std::fs::read_to_string(&captured).unwrap(),
            format!("10:00 {summary}")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn worker_lock_is_exclusive_and_records_pid() {
        let dir = temp_dir("lock");
        let path = worker_lock_path(&dir.join("apts"));
        let first = acquire_worker_lock(&path).unwrap();
        assert!(first.is_some());
        assert!(acquire_worker_lock(&path).unwrap().is_none());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            std::process::id().to_string()
        );
        drop(first);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            if acquire_worker_lock(&path).unwrap().is_some() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "lock remained held after being dropped"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
