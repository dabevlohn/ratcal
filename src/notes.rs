use std::collections::HashSet;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::db::Db;
use crate::i18n::{self, Key};
use crate::model::Event;
use crate::notify_time::format_offset;
use anyhow::{Context, Result};
use uuid::Uuid;

fn t(key: Key) -> &'static str {
    i18n::tr(i18n::current(), key)
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn notes_dir(apts_path: &Path) -> PathBuf {
    apts_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("notes")
}

pub fn is_note_id(token: &str) -> bool {
    let Ok(id) = Uuid::parse_str(token) else {
        return false;
    };
    id.get_version_num() == 4 && token == id.hyphenated().to_string()
}

pub fn new_note_id() -> String {
    Uuid::new_v4().hyphenated().to_string()
}

pub fn event_note_id(event: &Event) -> Option<&str> {
    event
        .description
        .as_deref()
        .filter(|token| is_note_id(token))
}

/// Read an event's note through its UUID reference. A missing reference or
/// missing file means the event has no note.
pub fn load_note(notes_dir: &Path, event: &Event) -> io::Result<Option<Vec<u8>>> {
    let Some(token) = event_note_id(event) else {
        return Ok(None);
    };
    match fs::read(notes_dir.join(token)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

pub fn load_note_text(notes_dir: &Path, event: &Event) -> String {
    load_note(notes_dir, event)
        .ok()
        .flatten()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}

fn write_note_file(notes_dir: &Path, token: &str, contents: &[u8]) -> io::Result<PathBuf> {
    if !is_note_id(token) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            t(Key::ErrNoteFileName),
        ));
    }
    fs::create_dir_all(notes_dir)?;
    let tmp = create_private_temp(notes_dir, token, contents)?;
    let target = notes_dir.join(token);
    if let Err(err) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(target)
}

/// Save note contents using the event's existing UUID, or allocate a new UUID
/// for an event that has no note yet. The reference is updated only after the
/// file is safely in place.
pub fn save_note(notes_dir: &Path, event: &mut Event, contents: &[u8]) -> io::Result<String> {
    let token = match event_note_id(event) {
        Some(token) => token.to_string(),
        None => new_note_id(),
    };
    write_note_file(notes_dir, &token, contents)?;
    event.description = Some(token.clone());
    Ok(token)
}

pub fn delete_note(notes_dir: &Path, event: &Event) {
    if let Some(token) = event_note_id(event) {
        let _ = fs::remove_file(notes_dir.join(token));
    }
}

fn safe_legacy_token(token: &str) -> bool {
    !token.is_empty()
        && token != "."
        && token != ".."
        && !token.starts_with('.')
        && !token.contains('/')
        && !token.contains('\\')
        && !token.contains('\0')
}

fn create_private_dir(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn copy_file_private(src: &Path, dst: &Path) -> io::Result<()> {
    let mut input = fs::File::open(src)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut output = options.open(dst)?;
    io::copy(&mut input, &mut output)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dst, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn copy_dir_all(src: &Path, dst: &Path) -> io::Result<()> {
    create_private_dir(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let target = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_all(&entry.path(), &target)?;
        } else if file_type.is_file() {
            copy_file_private(&entry.path(), &target)?;
        }
    }
    Ok(())
}

fn create_legacy_backup(db_path: &Path, notes_path: &Path) -> Result<PathBuf> {
    let data_dir = db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    fs::create_dir_all(data_dir)
        .with_context(|| format!("could not create data directory {}", data_dir.display()))?;
    let mut suffix = 0u32;
    let backup = loop {
        let name = if suffix == 0 {
            format!("backup-{secs}")
        } else {
            format!("backup-{secs}-{suffix}")
        };
        let candidate = data_dir.join(name);
        match create_private_dir(&candidate) {
            Ok(()) => break candidate,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => suffix += 1,
            Err(err) => {
                return Err(err)
                    .with_context(|| format!("could not create backup {}", candidate.display()));
            }
        }
    };
    if db_path.exists() {
        copy_file_private(db_path, &backup.join("apts"))
            .with_context(|| format!("could not back up {}", db_path.display()))?;
    }
    let meta = crate::meta::meta_path(db_path);
    if meta.exists() {
        copy_file_private(&meta, &backup.join("meta.toml"))
            .with_context(|| format!("could not back up {}", meta.display()))?;
    }
    if notes_path.exists() {
        copy_dir_all(notes_path, &backup.join("notes"))
            .with_context(|| format!("could not back up {}", notes_path.display()))?;
    }
    Ok(backup)
}

/// Convert old non-UUID note references and files into one UUID file per
/// event. Nothing is changed (and no backup is made) when no legacy data is
/// present, so repeated runs are no-ops.
pub fn migrate_legacy_notes(db: &mut Db) -> Result<()> {
    let notes_path = notes_dir(db.path());
    let mut old_files: Vec<String> = Vec::new();
    match fs::read_dir(&notes_path) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry?;
                if !entry.file_type()?.is_file() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.starts_with('.') && !is_note_id(&name) {
                    old_files.push(name);
                }
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    let legacy_indices: Vec<usize> = db
        .events()
        .iter()
        .enumerate()
        .filter_map(|(index, event)| {
            let token = event.description.as_deref()?;
            (!is_note_id(token)).then_some(index)
        })
        .collect();
    if legacy_indices.is_empty() && old_files.is_empty() {
        return Ok(());
    }

    create_legacy_backup(db.path(), &notes_path)?;

    for index in legacy_indices {
        let Some(original) = db.event(index).cloned() else {
            continue;
        };
        let Some(token) = original.description.clone() else {
            continue;
        };
        let mut updated = original;
        let contents = if safe_legacy_token(&token) {
            match fs::read(notes_path.join(&token)) {
                Ok(bytes) => Some(bytes),
                Err(err) if err.kind() == io::ErrorKind::NotFound => None,
                Err(err) => {
                    return Err(err).with_context(|| format!("could not read legacy note {token}"));
                }
            }
        } else {
            None
        };
        let new_file = if let Some(bytes) = contents {
            let token = save_note(&notes_path, &mut updated, &bytes)
                .with_context(|| format!("could not migrate note {token}"))?;
            Some(token)
        } else {
            updated.description = None;
            None
        };
        if let Err(err) = db.update(index, updated) {
            if let Some(token) = new_file {
                let _ = fs::remove_file(notes_path.join(token));
            }
            return Err(err);
        }
    }

    let referenced: HashSet<String> = db
        .events()
        .iter()
        .filter_map(|event| event.description.clone())
        .collect();
    for name in old_files {
        if referenced.contains(&name) {
            continue;
        }
        match fs::remove_file(notes_path.join(&name)) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(err).with_context(|| format!("could not remove legacy note {name}"));
            }
        }
    }
    Ok(())
}

fn legacy_notify_replacement(line: &[u8]) -> Option<String> {
    if line.len() != 6
        || line[0] != b'!'
        || line[3] != b':'
        || !line[1..3].iter().all(u8::is_ascii_digit)
        || !line[4..6].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let hours = u32::from(line[1] - b'0') * 10 + u32::from(line[2] - b'0');
    let minutes = u32::from(line[4] - b'0') * 10 + u32::from(line[5] - b'0');
    if hours > 48 || minutes > 59 {
        return None;
    }
    let offset = std::time::Duration::from_secs(u64::from(hours * 60 + minutes) * 60);
    Some(format!("!{}", format_offset(offset)))
}

fn rewrite_legacy_notify_first_line(bytes: &[u8]) -> Option<Vec<u8>> {
    let (line_part, rest) = match bytes.iter().position(|&b| b == b'\n') {
        Some(pos) => (&bytes[..pos], &bytes[pos..]),
        None => (bytes, &[][..]),
    };
    let (content, carriage_return) = if let Some(stripped) = line_part.strip_suffix(b"\r") {
        (stripped, b"\r".as_slice())
    } else {
        (line_part, b"".as_slice())
    };
    let replacement = legacy_notify_replacement(content)?;
    let mut out = replacement.into_bytes();
    out.extend_from_slice(carriage_return);
    out.extend_from_slice(rest);
    Some(out)
}

/// Inspect only the first bytes of a note file and return whether it can start
/// with a legacy `!HH:MM` notification line. This keeps ordinary notes from
/// being read in full on every database open.
fn has_legacy_notify_prefix(path: &Path) -> io::Result<bool> {
    let file = fs::File::open(path)?;
    let mut prefix = Vec::with_capacity(8);
    file.take(8).read_to_end(&mut prefix)?;
    if prefix.len() < 6 || legacy_notify_replacement(&prefix[..6]).is_none() {
        return Ok(false);
    }
    let line_end = match prefix.get(6) {
        None => true,
        Some(b'\n') => true,
        Some(b'\r') => prefix.get(7).is_none() || prefix.get(7) == Some(&b'\n'),
        Some(_) => false,
    };
    Ok(line_end)
}

/// Rewrite legacy `!HH:MM` notification lines into the strict canonical
/// offset syntax while preserving the remaining bytes and line endings.
pub fn migrate_legacy_notify_lines(apts_path: &Path) -> Result<()> {
    let notes_path = notes_dir(apts_path);
    let entries = match fs::read_dir(&notes_path) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    let mut changed = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_note_id(&name) {
            continue;
        }
        if !has_legacy_notify_prefix(&entry.path())
            .with_context(|| format!("could not read note {name} during migration"))?
        {
            continue;
        }
        let bytes = fs::read(entry.path())
            .with_context(|| format!("could not read note {name} during migration"))?;
        if let Some(updated) = rewrite_legacy_notify_first_line(&bytes) {
            changed.push((name, updated));
        }
    }
    if changed.is_empty() {
        return Ok(());
    }
    create_legacy_backup(apts_path, &notes_path)?;
    for (name, bytes) in changed {
        write_note_file(&notes_path, &name, &bytes)
            .with_context(|| format!("could not rewrite legacy notification line in {name}"))?;
    }
    Ok(())
}

pub struct PendingNote {
    pub event_index: usize,
    pub notes_dir: PathBuf,
    pub edit_path: PathBuf,
}

impl Drop for PendingNote {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.edit_path);
    }
}

fn create_private_temp(dir: &Path, label: &str, contents: &[u8]) -> io::Result<PathBuf> {
    for _ in 0..32 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let name = format!(
            ".{}-{}-{}-{}.tmp",
            label,
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed),
            nanos
        );
        let path = dir.join(name);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(mut file) => {
                if let Err(err) = file.write_all(contents) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(err);
                }
                return Ok(path);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        t(Key::ErrTempNoteFile),
    ))
}

pub fn prepare_note_edit(
    notes_dir: &Path,
    event: &Event,
    event_index: usize,
) -> io::Result<PendingNote> {
    let contents = load_note(notes_dir, event)?.unwrap_or_default();
    let edit_path = create_private_temp(
        &env::temp_dir(),
        &format!("{}-note", crate::app::app_id()),
        &contents,
    )?;
    Ok(PendingNote {
        event_index,
        notes_dir: notes_dir.to_path_buf(),
        edit_path,
    })
}

fn editor_command() -> String {
    for name in ["EDITOR", "CALCURSE_EDITOR", "VISUAL"] {
        if let Ok(value) = env::var(name)
            && !value.trim().is_empty()
        {
            return value;
        }
    }
    "vi".to_string()
}

pub fn run_editor(path: &Path) -> Result<(), String> {
    let editor = editor_command();
    let status = Command::new("sh")
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg(format!("{}-editor", crate::app::app_id()))
        .arg(path)
        .status()
        .map_err(|err| i18n::trf(i18n::current(), Key::ErrEditorStart, &[&err.to_string()]))?;
    if !status.success() {
        return Err(i18n::trf(
            i18n::current(),
            Key::ErrEditorExit,
            &[&status.to_string()],
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Event;
    use chrono::NaiveDate;

    static TEST_ID: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "calendar-notes-test-{}-{}-{}",
            name,
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn uuid_v4_shape(token: &str) -> bool {
        if token.len() != 36 {
            return false;
        }
        let bytes = token.as_bytes();
        for (i, &b) in bytes.iter().enumerate() {
            if matches!(i, 8 | 13 | 18 | 23) {
                if b != b'-' {
                    return false;
                }
            } else if !(b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                return false;
            }
        }
        bytes[14] == b'4' && matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
    }

    fn sample_event() -> Event {
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        Event::all_day(date, 1, "Событие")
    }

    #[test]
    fn generated_note_ids_are_lowercase_uuid_v4() {
        for _ in 0..32 {
            let id = new_note_id();
            assert!(uuid_v4_shape(&id), "{id}");
            assert!(is_note_id(&id), "{id}");
            assert!(!is_note_id(&id.to_uppercase()), "{id}");
        }
    }

    #[test]
    fn prepare_and_save_uses_new_uuid_then_rewrites_same_file() {
        let dir = temp_dir("roundtrip");
        let notes = dir.join("notes");
        let mut event = sample_event();
        let pending = prepare_note_edit(&notes, &event, 0).unwrap();
        assert_eq!(fs::read_to_string(&pending.edit_path).unwrap(), "");
        let edit_path = pending.edit_path.clone();
        fs::write(&edit_path, "новый текст").unwrap();

        let id = save_note(
            &pending.notes_dir,
            &mut event,
            &fs::read(&edit_path).unwrap(),
        )
        .unwrap();
        assert!(uuid_v4_shape(&id), "{id}");
        assert_eq!(event.description.as_deref(), Some(id.as_str()));
        assert_eq!(fs::read_to_string(notes.join(&id)).unwrap(), "новый текст");
        drop(pending);
        assert!(!edit_path.exists());

        let pending = prepare_note_edit(&notes, &event, 0).unwrap();
        assert_eq!(
            fs::read_to_string(&pending.edit_path).unwrap(),
            "новый текст"
        );
        fs::write(&pending.edit_path, "изменённый текст").unwrap();
        let same = save_note(
            &pending.notes_dir,
            &mut event,
            "изменённый текст".as_bytes(),
        )
        .unwrap();
        assert_eq!(same, id);
        assert_eq!(
            fs::read_to_string(notes.join(&id)).unwrap(),
            "изменённый текст"
        );
        drop(pending);
        let _ = fs::remove_dir_all(&dir);
    }

    fn backup_dirs(dir: &Path) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_type().map(|t| t.is_dir()).unwrap_or(false))
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("backup-"))
            })
            .collect();
        dirs.sort();
        dirs
    }

    #[test]
    fn migration_splits_shared_legacy_note_and_backs_up_once() {
        let dir = temp_dir("migrate-shared");
        let path = dir.join("apts");
        let notes = notes_dir(&path);
        let mut db = Db::open(&path).unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        let mut a = Event::all_day(date, 1, "A");
        a.description = Some("old-shared".into());
        db.add(a).unwrap();
        let mut b = Event::all_day(date, 2, "B");
        b.description = Some("old-shared".into());
        db.add(b).unwrap();
        let plain = Event::all_day(date, 3, "No note");
        db.add(plain).unwrap();
        let mut already_uuid = Event::all_day(date, 4, "Already UUID");
        let existing_id = save_note(&notes, &mut already_uuid, b"uuid text").unwrap();
        db.add(already_uuid).unwrap();
        fs::write(notes.join("old-shared"), "same text").unwrap();
        drop(db);

        let migrated = Db::open(&path).unwrap();
        let events = migrated.events();
        let id_a = events[0].description.clone().unwrap();
        let id_b = events[1].description.clone().unwrap();
        assert_ne!(id_a, id_b);
        assert!(uuid_v4_shape(&id_a) && uuid_v4_shape(&id_b));
        assert_eq!(fs::read_to_string(notes.join(&id_a)).unwrap(), "same text");
        assert_eq!(fs::read_to_string(notes.join(&id_b)).unwrap(), "same text");
        assert_eq!(events[2].description, None);
        assert_eq!(events[3].description.as_deref(), Some(existing_id.as_str()));
        assert_eq!(
            fs::read_to_string(notes.join(&existing_id)).unwrap(),
            "uuid text"
        );
        assert!(!notes.join("old-shared").exists());

        let backups = backup_dirs(&dir);
        assert_eq!(backups.len(), 1);
        let backup = &backups[0];
        assert!(backup.join("apts").exists());
        assert_eq!(
            fs::read_to_string(backup.join("notes/old-shared")).unwrap(),
            "same text"
        );
        let backup_apts = fs::read_to_string(backup.join("apts")).unwrap();
        assert!(backup_apts.contains("old-shared"), "{backup_apts}");
        let backup_files = fs::read_dir(backup.join("notes")).unwrap().count();
        assert_eq!(backup_files, 2);
        drop(migrated);

        let before = Db::open(&path).unwrap();
        let snapshot = before.events().to_vec();
        let notes_before: Vec<String> = fs::read_dir(&notes)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        drop(before);
        let after = Db::open(&path).unwrap();
        assert_eq!(after.events(), snapshot.as_slice());
        let mut notes_after: Vec<String> = fs::read_dir(&notes)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        let mut notes_before = notes_before;
        notes_before.sort();
        notes_after.sort();
        assert_eq!(notes_after, notes_before);
        assert_eq!(backup_dirs(&dir).len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_rewrites_legacy_notify_lines_and_preserves_body() {
        let dir = temp_dir("migrate-notify");
        let path = dir.join("apts");
        let notes = notes_dir(&path);
        let mut db = Db::open(&path).unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        let cases = [
            ("!00:15\nBody\n", "!15m\nBody\n"),
            ("!01:30\r\nBody\r\nSecond", "!1h30m\r\nBody\r\nSecond"),
            ("!1:30\n", "!1:30\n"),
            ("!00:00", "!0m"),
            ("!00:15\r", "!15m\r"),
            ("!00:15\rBody", "!00:15\rBody"),
            ("!99:99\nBody\n", "!99:99\nBody\n"),
            ("!tomorrow\nBody\n", "!tomorrow\nBody\n"),
            ("!1h2m\nBody", "!1h2m\nBody"),
        ];
        let mut ids = Vec::new();
        for (index, (input, _)) in cases.iter().enumerate() {
            let mut event = Event::all_day(date, index as i64 + 1, format!("Event {index}"));
            let id = save_note(&notes, &mut event, input.as_bytes()).unwrap();
            ids.push(id);
            db.add(event).unwrap();
        }
        drop(db);

        let migrated = Db::open(&path).unwrap();
        for ((_, expected), id) in cases.iter().zip(&ids) {
            assert_eq!(
                fs::read(notes.join(id)).unwrap(),
                expected.as_bytes(),
                "note {id}"
            );
        }
        let backups = backup_dirs(&dir);
        assert_eq!(backups.len(), 1);
        assert_eq!(
            fs::read(backups[0].join("notes").join(&ids[0])).unwrap(),
            cases[0].0.as_bytes()
        );
        drop(migrated);

        let mtimes: Vec<(String, SystemTime)> = ids
            .iter()
            .map(|id| {
                (
                    id.clone(),
                    fs::metadata(notes.join(id)).unwrap().modified().unwrap(),
                )
            })
            .collect();
        let again = Db::open(&path).unwrap();
        for ((_, expected), id) in cases.iter().zip(&ids) {
            assert_eq!(fs::read(notes.join(id)).unwrap(), expected.as_bytes());
        }
        for (id, modified) in mtimes {
            assert_eq!(
                fs::metadata(notes.join(&id)).unwrap().modified().unwrap(),
                modified,
                "second run rewrote {id}"
            );
        }
        assert_eq!(backup_dirs(&dir).len(), 1);
        drop(again);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backups_never_overwrite_an_existing_backup() {
        let dir = temp_dir("backup-unique");
        let path = dir.join("apts");
        let notes = notes_dir(&path);
        fs::write(&path, "apts data").unwrap();
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join(new_note_id()), "note data").unwrap();
        let first = create_legacy_backup(&path, &notes).unwrap();
        let second = create_legacy_backup(&path, &notes).unwrap();
        assert_ne!(first, second);
        assert!(first.exists() && second.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn legacy_backups_are_private_even_for_public_sources() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("backup-private");
        let path = dir.join("apts");
        let notes = notes_dir(&path);
        fs::create_dir_all(&notes).unwrap();
        fs::write(&path, "apts").unwrap();
        let meta = crate::meta::meta_path(&path);
        fs::write(&meta, "meta").unwrap();
        let note = notes.join(new_note_id());
        fs::write(&note, "note").unwrap();
        for file in [&path, &meta, &note] {
            fs::set_permissions(file, fs::Permissions::from_mode(0o644)).unwrap();
        }
        fs::set_permissions(&notes, fs::Permissions::from_mode(0o755)).unwrap();

        let backup = create_legacy_backup(&path, &notes).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&backup), 0o700);
        assert_eq!(mode(&backup.join("notes")), 0o700);
        assert_eq!(mode(&backup.join("apts")), 0o600);
        assert_eq!(mode(&backup.join("meta.toml")), 0o600);
        assert_eq!(
            mode(&backup.join("notes").join(note.file_name().unwrap())),
            0o600
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_without_legacy_data_is_a_noop() {
        let dir = temp_dir("migrate-noop");
        let path = dir.join("apts");
        let notes = notes_dir(&path);
        let mut db = Db::open(&path).unwrap();
        let mut event = sample_event();
        let id = save_note(&notes, &mut event, b"text").unwrap();
        db.add(event).unwrap();
        drop(db);
        let reopened = Db::open(&path).unwrap();
        assert_eq!(
            reopened.events()[0].description.as_deref(),
            Some(id.as_str())
        );
        assert!(backup_dirs(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migration_clears_missing_or_unsafe_legacy_reference() {
        let dir = temp_dir("migrate-missing");
        let path = dir.join("apts");
        let notes = notes_dir(&path);
        let mut db = Db::open(&path).unwrap();
        let mut event = sample_event();
        event.description = Some("../escape".into());
        db.add(event).unwrap();
        drop(db);
        let migrated = Db::open(&path).unwrap();
        assert_eq!(migrated.events()[0].description, None);
        assert_eq!(backup_dirs(&dir).len(), 1);
        drop(migrated);
        let again = Db::open(&path).unwrap();
        assert_eq!(again.events()[0].description, None);
        assert_eq!(backup_dirs(&dir).len(), 1);
        let _ = fs::remove_dir_all(&dir);
        let _ = notes;
    }

    #[test]
    fn unsafe_and_legacy_tokens_are_rejected_without_reads() {
        assert!(!is_note_id("7"));
        assert!(!is_note_id("apt-1"));
        assert!(!is_note_id("../escape"));
        assert!(!is_note_id("dir/file"));
        assert!(!is_note_id(".."));
        let dir = temp_dir("unsafe");
        let notes = dir.join("notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("apt-1"), "old").unwrap();
        let mut event = sample_event();
        event.description = Some("apt-1".into());
        assert_eq!(load_note(&notes, &event).unwrap(), None);
        assert!(write_note_file(&notes, "../escape", b"x").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_uuid_file_means_no_note() {
        let dir = temp_dir("missing");
        let notes = dir.join("notes");
        let mut event = sample_event();
        save_note(&notes, &mut event, b"one").unwrap();
        let other = Event::all_day(NaiveDate::from_ymd_opt(2026, 12, 25).unwrap(), 2, "Другое");
        assert_eq!(load_note(&notes, &other).unwrap(), None);
        let mut ghost = sample_event();
        ghost.description = Some(new_note_id());
        assert_eq!(load_note(&notes, &ghost).unwrap(), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_note_less_events_get_distinct_uuid_files() {
        let dir = temp_dir("two");
        let notes = dir.join("notes");
        let mut first = sample_event();
        let mut second = Event::all_day(NaiveDate::from_ymd_opt(2026, 12, 25).unwrap(), 2, "Два");
        let first_id = save_note(&notes, &mut first, b"!15m").unwrap();
        let second_id = save_note(&notes, &mut second, b"!30m").unwrap();
        assert_ne!(first_id, second_id);
        assert!(uuid_v4_shape(&first_id) && uuid_v4_shape(&second_id));
        assert_eq!(fs::read_to_string(notes.join(&first_id)).unwrap(), "!15m");
        assert_eq!(fs::read_to_string(notes.join(&second_id)).unwrap(), "!30m");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_one_note_keeps_the_other() {
        let dir = temp_dir("delete");
        let notes = dir.join("notes");
        let mut first = sample_event();
        let mut second = Event::all_day(NaiveDate::from_ymd_opt(2026, 12, 25).unwrap(), 2, "Два");
        let first_id = save_note(&notes, &mut first, b"one").unwrap();
        let second_id = save_note(&notes, &mut second, b"two").unwrap();
        delete_note(&notes, &first);
        assert!(!notes.join(&first_id).exists());
        assert_eq!(fs::read_to_string(notes.join(&second_id)).unwrap(), "two");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn temp_note_files_are_private() {
        let dir = temp_dir("private");
        let notes = dir.join("notes");
        let event = sample_event();
        let pending = prepare_note_edit(&notes, &event, 0).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&pending.edit_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        let mut saved_event = sample_event();
        let saved = save_note(&notes, &mut saved_event, b"note").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(notes.join(&saved))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        let edit_path = pending.edit_path.clone();
        drop(pending);
        assert!(!edit_path.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
