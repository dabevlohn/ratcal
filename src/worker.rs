use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Local, NaiveDateTime};

use crate::config;
use crate::db::Db;
use crate::i18n::{self, Key};
use crate::input;
use crate::model::Event;
use crate::note;
use crate::notes;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    apts: Option<(SystemTime, u64)>,
    notes: Option<(SystemTime, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FireKey {
    identity: String,
    start: NaiveDateTime,
    notify_secs: i64,
}

#[derive(Debug, Clone)]
struct FireEntry {
    key: FireKey,
    fire_at: DateTime<Local>,
}

struct Worker {
    db_path: PathBuf,
    command: String,
    parse: fn(&str) -> Option<i64>,
    events: Vec<Event>,
    /// Notification offset in seconds for each event, indexed like `events`.
    notes: Vec<Option<i64>>,
    fired: HashSet<FireKey>,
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
    fn new(db_path: &Path, command: String, parse: fn(&str) -> Option<i64>) -> Result<Self> {
        let snapshot = snapshot_for(db_path);
        let db = Db::open(db_path)?;
        let events = db.events().to_vec();
        let notes = events
            .iter()
            .map(|event| load_note_seconds(db_path, event, parse))
            .collect();
        Ok(Self {
            db_path: db_path.to_path_buf(),
            command,
            parse,
            events,
            notes,
            fired: HashSet::new(),
            snapshot,
        })
    }

    fn reload(&mut self) -> Result<()> {
        let db = Db::open(&self.db_path)?;
        let events = db.events().to_vec();
        let notes = events
            .iter()
            .map(|event| load_note_seconds(&self.db_path, event, self.parse))
            .collect();
        self.events = events;
        self.notes = notes;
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

    fn candidates(&self, now: DateTime<Local>) -> Vec<FireEntry> {
        let now_naive = now.naive_local();
        let from = now.date_naive();
        let to = (now + chrono::Duration::hours(24)).date_naive();
        let mut entries = Vec::new();
        for (index, event) in self.events.iter().enumerate() {
            let Some(notify_secs) = self.notes.get(index).copied().flatten() else {
                continue;
            };
            let identity = fire_identity(event, index);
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
                entries.push(FireEntry {
                    key: FireKey {
                        identity: identity.clone(),
                        start,
                        notify_secs,
                    },
                    fire_at,
                });
            }
        }
        let _ = now_naive;
        entries
    }

    fn tick(&mut self, now: DateTime<Local>) -> Option<Duration> {
        self.maybe_reload();
        let entries = self.candidates(now);
        let keys: HashSet<FireKey> = entries.iter().map(|entry| entry.key.clone()).collect();
        self.fired.retain(|key| keys.contains(key));

        let mut next_fire: Option<DateTime<Local>> = None;
        let stale_before = now - chrono::Duration::seconds(60);
        for entry in &entries {
            if entry.fire_at > now {
                next_fire = Some(match next_fire {
                    Some(current) => current.min(entry.fire_at),
                    None => entry.fire_at,
                });
                continue;
            }
            if entry.fire_at < stale_before || self.fired.contains(&entry.key) {
                continue;
            }
            self.fired.insert(entry.key.clone());
            run_command(&self.command);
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
    fn run_until(&mut self, stop_at: DateTime<Local>) {
        while Local::now() < stop_at {
            let now = Local::now();
            let wait = self
                .tick(now)
                .unwrap_or(Duration::from_secs(1))
                .min(Duration::from_secs(1));
            let remaining = stop_at - Local::now();
            let wait = wait.min(remaining.to_std().unwrap_or_default());
            std::thread::park_timeout(wait);
        }
    }
}

fn fire_identity(event: &Event, index: usize) -> String {
    if let Some(uid) = &event.uid {
        return format!("uid:{uid}");
    }
    if let Some(token) = event
        .description
        .as_deref()
        .filter(|token| notes::safe_token(token))
    {
        return format!("note:{token}");
    }
    format!("idx:{index}")
}

fn load_note_seconds(db_path: &Path, event: &Event, parse: fn(&str) -> Option<i64>) -> Option<i64> {
    let token = event
        .description
        .as_deref()
        .filter(|token| notes::safe_token(token))?;
    let bytes = std::fs::read(notes::notes_dir(db_path).join(token)).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let parts = note::parse_note_with(&text, parse);
    parts.notify.and_then(|value| parse(&value))
}

fn run_command(command: &str) {
    if command.trim().is_empty() {
        return;
    }
    let mut cmd = std::process::Command::new("sh");
    cmd.arg("-c")
        .arg(command)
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
    let cfg = config::load_default()?;
    let command = cfg.notify_command;
    if command.trim().is_empty() {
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
            let mut worker = Worker::new(&db_path, command, input::parse_duration)?;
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
    use chrono::Timelike;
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
    fn loads_note_notification_seconds_with_test_parser() {
        let dir = temp_dir("parse");
        let db_path = dir.join("apts");
        let mut db = Db::open(&db_path).unwrap();
        let start = chrono::NaiveDate::from_ymd_opt(2026, 12, 24)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        let mut event = Event::timed_with_duration(start, 3600, "Event");
        event.description = Some("apt-1".into());
        db.add(event).unwrap();
        notes::save_note(&notes::notes_dir(&db_path), "apt-1", b"!00:00:02\nBody").unwrap();
        let worker = Worker::new(&db_path, String::new(), input::parse_duration_test).unwrap();
        assert_eq!(worker.notes, vec![Some(2)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fires_once_three_seconds_before_with_two_second_notify() {
        let dir = temp_dir("once");
        let marker = dir.join("marker");
        let start = Local::now().naive_local() + chrono::Duration::seconds(3);
        let event = Event::timed_with_duration(start, 3600, "Soon");
        let workers_note = note::parse_note_with("!00:00:02", input::parse_duration_test)
            .notify
            .and_then(|value| input::parse_duration_test(&value));
        assert_eq!(workers_note, Some(2));
        let mut worker = Worker {
            db_path: dir.join("apts"),
            command: marker_command(&marker),
            parse: input::parse_duration_test,
            events: vec![event],
            notes: vec![workers_note],
            fired: HashSet::new(),
            snapshot: Snapshot {
                apts: None,
                notes: None,
            },
        };
        let stop_at = Local::now() + chrono::Duration::seconds(3);
        worker.run_until(stop_at);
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
        let handle = std::thread::spawn(move || {
            let mut worker =
                Worker::new(&db_path_worker, command, input::parse_duration_test).unwrap();
            worker.run_until(Local::now() + chrono::Duration::seconds(6));
        });
        std::thread::sleep(Duration::from_millis(100));

        let now = Local::now().naive_local();
        let start = now.date().and_hms_opt(now.hour(), now.minute(), 0).unwrap();
        let notes_dir = notes::notes_dir(&db_path);
        notes::save_note(&notes_dir, "apt-1", b"!0\none").unwrap();
        let mut db = Db::open(&db_path).unwrap();
        let mut first = Event::timed_with_duration(start, 3600, "First");
        first.description = Some("apt-1".into());
        db.add(first).unwrap();
        assert!(
            poll_len(&marker, 1, Duration::from_secs(3)),
            "first event was not picked up"
        );

        let now = Local::now().naive_local();
        let start2 = now.date().and_hms_opt(now.hour(), now.minute(), 0).unwrap();
        notes::save_note(&notes_dir, "apt-2", b"!0\ntwo").unwrap();
        let mut second = Event::timed_with_duration(start2, 3600, "Second");
        second.description = Some("apt-2".into());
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
        let _ = handle.join();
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
        assert!(acquire_worker_lock(&path).unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
