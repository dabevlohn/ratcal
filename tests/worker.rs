use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate, NaiveDateTime, TimeZone};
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

fn base_time() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 24)
        .unwrap()
        .and_hms_opt(10, 0, 0)
        .unwrap()
}

fn local_time(naive: NaiveDateTime) -> chrono::DateTime<Local> {
    Local.from_local_datetime(&naive).single().unwrap()
}

fn add_event(
    db: &mut Db,
    db_path: &Path,
    uid: Option<&str>,
    start: NaiveDateTime,
    summary: &str,
    note: &str,
) {
    let mut event = Event::timed_with_duration(start, 3600, summary);
    event.uid = uid.map(str::to_string);
    notes::save_note(&notes::notes_dir(db_path), &mut event, note.as_bytes()).unwrap();
    db.add(event).unwrap();
}

fn capture_command(out: &Path) -> String {
    format!("printf '%s' \"$NOTIFY_MESSAGE\" > '{}/'$$", out.display())
}

fn read_messages(out: &Path) -> Vec<String> {
    let mut messages: Vec<String> = fs::read_dir(out)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| fs::read_to_string(entry.path()).unwrap())
        .collect();
    messages.sort();
    messages
}

fn wait_for_count(out: &Path, expected: usize, timeout: Duration) -> Vec<String> {
    let deadline = Instant::now() + timeout;
    loop {
        let messages = read_messages(out);
        if messages.len() >= expected || Instant::now() >= deadline {
            return messages;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn settled_messages(out: &Path, expected: usize, timeout: Duration) -> Vec<String> {
    let _ = wait_for_count(out, expected, timeout);
    std::thread::sleep(Duration::from_millis(150));
    read_messages(out)
}

#[test]
fn simultaneous_events_each_run_the_command() {
    let dir = temp_dir("simultaneous");
    let db_path = dir.join("apts");
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    let start = base_time();
    let later = start + chrono::Duration::minutes(1);
    let mut db = Db::open(&db_path).unwrap();
    add_event(&mut db, &db_path, Some("uid-a"), start, "Alpha", "!0m");
    add_event(&mut db, &db_path, Some("uid-b"), start, "Beta", "!0m");
    add_event(&mut db, &db_path, Some("uid-c"), later, "Gamma", "!1m");
    drop(db);

    let mut worker = WorkerHarness::new(&db_path, capture_command(&out)).unwrap();
    worker.tick_at(local_time(start));
    let messages = settled_messages(&out, 3, Duration::from_secs(3));
    assert_eq!(
        messages,
        vec![
            "10:00 Alpha".to_string(),
            "10:00 Beta".to_string(),
            "10:01 Gamma".to_string()
        ]
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn identical_text_with_different_uids_fires_twice() {
    let dir = temp_dir("same-text-uids");
    let db_path = dir.join("apts");
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    let start = base_time();
    let mut db = Db::open(&db_path).unwrap();
    add_event(&mut db, &db_path, Some("uid-one"), start, "Same", "!0m");
    add_event(&mut db, &db_path, Some("uid-two"), start, "Same", "!0m");
    drop(db);

    let mut worker = WorkerHarness::new(&db_path, capture_command(&out)).unwrap();
    worker.tick_at(local_time(start));
    let messages = settled_messages(&out, 2, Duration::from_secs(3));
    assert_eq!(messages, vec!["10:00 Same", "10:00 Same"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn identical_text_with_different_notes_fires_twice() {
    let dir = temp_dir("same-text-notes");
    let db_path = dir.join("apts");
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    let start = base_time();
    let mut db = Db::open(&db_path).unwrap();
    add_event(&mut db, &db_path, None, start, "Same", "!0m");
    add_event(&mut db, &db_path, None, start, "Same", "!0m");
    drop(db);

    let mut worker = WorkerHarness::new(&db_path, capture_command(&out)).unwrap();
    worker.tick_at(local_time(start));
    let messages = settled_messages(&out, 2, Duration::from_secs(3));
    assert_eq!(messages, vec!["10:00 Same", "10:00 Same"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn different_offsets_with_same_fire_time_fire_twice() {
    let dir = temp_dir("same-fire-time");
    let db_path = dir.join("apts");
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    let start = base_time();
    let later = start + chrono::Duration::minutes(30);
    let mut db = Db::open(&db_path).unwrap();
    add_event(&mut db, &db_path, Some("uid-a"), start, "Alpha", "!0m");
    add_event(&mut db, &db_path, Some("uid-b"), later, "Beta", "!30m");
    drop(db);

    let mut worker = WorkerHarness::new(&db_path, capture_command(&out)).unwrap();
    worker.tick_at(local_time(start));
    let messages = settled_messages(&out, 2, Duration::from_secs(3));
    assert_eq!(messages, vec!["10:00 Alpha", "10:30 Beta"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ten_events_at_the_same_time_fire_ten_times() {
    let dir = temp_dir("ten");
    let db_path = dir.join("apts");
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    let start = base_time();
    let mut db = Db::open(&db_path).unwrap();
    for index in 0..10 {
        add_event(
            &mut db,
            &db_path,
            Some(&format!("uid-{index}")),
            start,
            &format!("Event {index}"),
            "!0m",
        );
    }
    drop(db);

    let mut worker = WorkerHarness::new(&db_path, capture_command(&out)).unwrap();
    worker.tick_at(local_time(start));
    let messages = settled_messages(&out, 10, Duration::from_secs(3));
    let expected: Vec<String> = (0..10)
        .map(|index| format!("10:00 Event {index}"))
        .collect();
    assert_eq!(messages, expected);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reload_without_changes_does_not_refire() {
    let dir = temp_dir("reload-same");
    let db_path = dir.join("apts");
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    let start = base_time();
    let mut db = Db::open(&db_path).unwrap();
    add_event(&mut db, &db_path, Some("uid-a"), start, "Alpha", "!0m");
    drop(db);

    let mut worker = WorkerHarness::new(&db_path, capture_command(&out)).unwrap();
    worker.tick_at(local_time(start));
    assert_eq!(
        settled_messages(&out, 1, Duration::from_secs(3)),
        vec!["10:00 Alpha"]
    );
    worker.reload_now().unwrap();
    worker.tick_at(local_time(start + chrono::Duration::seconds(1)));
    assert_eq!(
        settled_messages(&out, 1, Duration::from_secs(1)),
        vec!["10:00 Alpha"]
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn editing_one_event_time_refires_only_that_event() {
    let dir = temp_dir("edit-time");
    let db_path = dir.join("apts");
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    let start = base_time();
    let new_start = start + chrono::Duration::minutes(5);
    let mut db = Db::open(&db_path).unwrap();
    add_event(&mut db, &db_path, Some("uid-a"), start, "Alpha", "!0m");
    add_event(&mut db, &db_path, Some("uid-b"), start, "Beta", "!0m");
    drop(db);

    let mut worker = WorkerHarness::new(&db_path, capture_command(&out)).unwrap();
    worker.tick_at(local_time(start));
    assert_eq!(
        settled_messages(&out, 2, Duration::from_secs(3)),
        vec!["10:00 Alpha", "10:00 Beta"]
    );

    let mut db = Db::open(&db_path).unwrap();
    let mut edited = db.events()[0].clone();
    edited.start = new_start;
    db.update(0, edited).unwrap();
    drop(db);

    worker.reload_now().unwrap();
    worker.tick_at(local_time(new_start));
    let messages = settled_messages(&out, 3, Duration::from_secs(3));
    assert_eq!(messages, vec!["10:00 Alpha", "10:00 Beta", "10:05 Alpha"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn editing_notification_offset_refires_at_the_new_time() {
    let dir = temp_dir("edit-offset");
    let db_path = dir.join("apts");
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    let start = base_time();
    let event_start = start + chrono::Duration::minutes(30);
    let mut db = Db::open(&db_path).unwrap();
    add_event(
        &mut db,
        &db_path,
        Some("uid-a"),
        event_start,
        "Alpha",
        "!10m",
    );
    drop(db);

    let mut worker = WorkerHarness::new(&db_path, capture_command(&out)).unwrap();
    let first_fire = start + chrono::Duration::minutes(20);
    worker.tick_at(local_time(first_fire));
    assert_eq!(
        settled_messages(&out, 1, Duration::from_secs(3)),
        vec!["10:30 Alpha"]
    );

    let db = Db::open(&db_path).unwrap();
    let mut event = db.events()[0].clone();
    notes::save_note(&notes::notes_dir(&db_path), &mut event, b"!5m").unwrap();
    drop(db);
    worker.reload_now().unwrap();
    let new_fire = start + chrono::Duration::minutes(25);
    worker.tick_at(local_time(new_fire));
    assert_eq!(
        settled_messages(&out, 2, Duration::from_secs(3)),
        vec!["10:30 Alpha", "10:30 Alpha"]
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn deleting_one_simultaneous_event_before_fire_fires_the_other_once() {
    let dir = temp_dir("delete-before");
    let db_path = dir.join("apts");
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    let start = base_time();
    let event_start = start + chrono::Duration::minutes(1);
    let mut db = Db::open(&db_path).unwrap();
    add_event(
        &mut db,
        &db_path,
        Some("uid-a"),
        event_start,
        "Alpha",
        "!1m",
    );
    add_event(&mut db, &db_path, Some("uid-b"), event_start, "Beta", "!1m");
    drop(db);

    let mut worker = WorkerHarness::new(&db_path, capture_command(&out)).unwrap();
    worker.tick_at(local_time(start - chrono::Duration::seconds(30)));
    assert!(read_messages(&out).is_empty());

    let mut db = Db::open(&db_path).unwrap();
    db.remove(1).unwrap();
    drop(db);
    worker.reload_now().unwrap();
    worker.tick_at(local_time(start));
    let messages = settled_messages(&out, 1, Duration::from_secs(3));
    assert_eq!(messages, vec!["10:01 Alpha"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn slow_command_does_not_delay_the_other_notifications() {
    let dir = temp_dir("slow");
    let db_path = dir.join("apts");
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    let start = base_time();
    let mut db = Db::open(&db_path).unwrap();
    add_event(&mut db, &db_path, Some("uid-slow"), start, "Slow", "!0m");
    add_event(&mut db, &db_path, Some("uid-fast"), start, "Fast", "!0m");
    drop(db);

    let command = format!(
        "if [ \"$EVENT_TITLE\" = Slow ]; then sleep 1; fi; printf '%s' \"$NOTIFY_MESSAGE\" > '{}/'$$",
        out.display()
    );
    let mut worker = WorkerHarness::new(&db_path, command).unwrap();
    worker.tick_at(local_time(start));
    let fast_deadline = Instant::now() + Duration::from_millis(700);
    let mut saw_fast_early = false;
    while Instant::now() < fast_deadline {
        if read_messages(&out)
            .iter()
            .any(|message| message == "10:00 Fast")
        {
            saw_fast_early = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(saw_fast_early, "fast notification waited for slow command");
    let messages = settled_messages(&out, 2, Duration::from_secs(3));
    assert_eq!(messages, vec!["10:00 Fast", "10:00 Slow"]);
    let _ = fs::remove_dir_all(&dir);
}
