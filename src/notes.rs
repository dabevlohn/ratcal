use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::i18n::{self, Key};
use crate::model::Event;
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
        let first_id = save_note(&notes, &mut first, b"!00:15").unwrap();
        let second_id = save_note(&notes, &mut second, b"!00:30").unwrap();
        assert_ne!(first_id, second_id);
        assert!(uuid_v4_shape(&first_id) && uuid_v4_shape(&second_id));
        assert_eq!(fs::read_to_string(notes.join(&first_id)).unwrap(), "!00:15");
        assert_eq!(
            fs::read_to_string(notes.join(&second_id)).unwrap(),
            "!00:30"
        );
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
