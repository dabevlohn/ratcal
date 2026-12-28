use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate, TimeZone};
use ratcal::db::Db;
use ratcal::model::Event;
use ratcal::notes;
use ratcal::worker::WorkerHarness;

static TEST_ID: AtomicU64 = AtomicU64::new(0);

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "calendar-worker-integration-{}-{}-{}",
        name,
        std::process::id(),
        TEST_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn add_event(
    db: &mut Db,
    db_path: &Path,
    uid: &str,
    start: chrono::NaiveDateTime,
    summary: &str,
    note: &str,
) {
    let mut event = Event::timed_with_duration(start, 3600, summary);
    event.uid = Some(uid.to_string());
    notes::save_note(&notes::notes_dir(db_path), &mut event, note.as_bytes()).unwrap();
    db.add(event).unwrap();
}

fn capture_command(out: &Path) -> String {
    format!(
        "printf '%s' \"$NOTIFY_MESSAGE\" > '{}/'$$",
        out.display()
    )
}

fn captured_messages(out: &Path, expected: usize, timeout: Duration) -> Vec<String> {
    let deadline = Instant::now() + timeout;
    loop {
        let mut messages: Vec<String> = fs::read_dir(out)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| fs::read_to_string(entry.path()).unwrap())
            .collect();
        messages.sort();
        if messages.len() >= expected || Instant::now() >= deadline {
            return messages;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn simultaneous_events_each_run_the_command() {
    let dir = temp_dir("simultaneous");
    let db_path = dir.join("apts");
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    let start = NaiveDate::from_ymd_opt(2026, 12, 24)
        .unwrap()
        .and_hms_opt(10, 0, 0)
        .unwrap();
    let later = start + chrono::Duration::minutes(1);
    let mut db = Db::open(&db_path).unwrap();
    add_event(&mut db, &db_path, "uid-a", start, "Alpha", "!0m");
    add_event(&mut db, &db_path, "uid-b", start, "Beta", "!0m");
    add_event(&mut db, &db_path, "uid-c", later, "Gamma", "!1m");
    drop(db);

    let mut worker = WorkerHarness::new(&db_path, capture_command(&out)).unwrap();
    let now = Local.with_ymd_and_hms(2026, 12, 24, 10, 0, 0).unwrap();
    worker.tick_at(now);
    let messages = captured_messages(&out, 3, Duration::from_secs(3));
    std::thread::sleep(Duration::from_millis(150));
    let messages_after = captured_messages(&out, messages.len(), Duration::from_millis(50));
    assert_eq!(
        messages_after,
        vec![
            "10:00 Alpha".to_string(),
            "10:00 Beta".to_string(),
            "10:01 Gamma".to_string()
        ]
    );
    let _ = fs::remove_dir_all(&dir);
}
