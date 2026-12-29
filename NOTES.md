# rcal notes

- M0/M2: the crate lives in `rcal/`; the reference checkouts stay outside this repository.
- M2: fixed theme (gray foreground, terminal default background), no config; week numbers dim gray, event days pale yellow, note popup frame pale green.
- M2: calendar week numbers match `ncal -w` (`%U` of the Sunday ending each Monday-start week).
- M2: successful mutations are saved immediately; the calcurse explicit-save step is omitted.
- M2: edit/delete/view act only in the events panel, add works in both, matching calcurse; the
  recurrence editor and notes viewer are deferred (`r`/`>` ignored), only recurrence-aware delete.
- M2: `n` in events edits a note via `$EDITOR`; all-day notes use `notes/<apts id>`, timed ones
  `notes/apt-<n>` because apts has no appointment id.
- M2: add with an empty summary cancels creation; edit start keeps the end fixed, move keeps duration.
- M1: `uid` and `last-modified` stay in the model only; M3 will persist them in a sidecar file.
- M3: UID/LAST-MODIFIED live in `meta.toml` next to `apts`, keyed by event fingerprint; `Db::update` keeps UID and bumps mtime.
- M3: custom minimal RFC 5545 subset in `src/ics.rs`; VTODO skipped, TZID parsed as local time with a report line, Z converted to local.
- M3: `rcal -x` without selector exports all; `--id` matches all-day apts ids, `--date` matches events occurring that day.
- M3: `DESCRIPTION` is the note content (notes stored in `notes/<token>`); export reads and import writes it back.
- M4: `-n/--next` ported as pure `next_appointment` (timed-only, >now, 24h window, minutes rounded up) with golden tests; verified against `/usr/bin/calcurse -n`.
- M4: other non-interactive calcurse flags (query/format/filter/purge/grep/dump/status/daemon) were skipped as each exceeds the <30-line rule.
- M5: config is `~/.config/rcal/config.toml`, missing file creates a commented `0600` template and errors; `password_cmd` wins over `password` and runs via `sh -c` using its first output line.
- M5: sync state lives next to `apts` as `caldav-state.toml` (uid, href, etag, content hash, last-synced); v1 never propagates deletions.
- M5: same-UID differing content is a conflict only if both sides changed since the last state; newer `LAST-MODIFIED` wins, the loser is saved with a new UID and pushed in the same pass.
- M5: manual sync only; `rcal --sync` or `s`/`S` in the UI (autosave frees calcurse's save key), synchronous, transport = ureq+rustls with PROPFIND/GET/PUT and ETag preconditions.
- M5: no REPORT request; PROPFIND Depth 1 requests href, resourcetype, getcontenttype and getetag; collections/non-calendar resources are skipped, and only new/changed ETags are GET-ed.
- M5: sync logs detailed progress to stderr; the TUI suspends its screen during sync so logs are visible in the terminal (`rcal --sync` logs directly).
- M6: `cargo fmt`, `cargo clippy -q` and `cargo build --release` are clean; README is 40 lines.
- M6: acceptance checked: all 12 calcurse `ical-*.ical` fixtures import/export/import/export identically, `rcal -n` matches `/usr/bin/calcurse -n`, and fake + mock-TCP syncs show zero work on a consecutive no-change pass.
- M7 security: note temp files use `create_new`+`0600`; CalDAV URLs/hrefs restricted to configured http(s) origin and query/userinfo redacted in logs; terminal output from remote/import is sanitized; config Debug redacts secrets; `verify_tls=false` logs a warning; data files are written `0600`; ICS/input parser unicode/overflow panics fixed.
- M7 perf: `ensure_uids` uses a UID `HashSet` (no O(n²) rescans); `meta::load` indexes fingerprints by `HashMap`; sync state uses indexed `StateStore` for O(1) upsert/lookup; no-op `ensure_uids` avoids cloning. UI `build_rows`/`commit` remain the main residual costs at 10k events (see `PROFILING.md`).
- P1: display name comes from argv[0] file stem (`app::app_name`); protocol/path identifiers use its ASCII-safe form (`app::app_id`), and a test forbids the legacy name literal in `src/`.
- P2: config and data roots are `dirs::{config,data}_dir()/app_name()`; operational commands create the `0600` template on first use, and the CalDAV state stays beside `apts`.
- P3: locale is the first non-empty of `LC_ALL`/`LC_MESSAGES`/`LANG` reduced to `ru` (else `en`); `App` carries the locale, tables live in `src/i18n.rs`, and `-n` keeps the calcurse line format with a translated heading.
- P4: layout uses fixed 23-cell calendar/left column, configurable `[ui] middle_width` (default 36, clamp 20..=80, shrunk only below left+middle+10), padded note text, focus-only plain calendar frame, and a localized today module with 5-row big digits.
- P5: sync state maps synced uids to href/etag; local deletions send CalDAV DELETE with If-Match after the merge, 412 restores the remote event, 404 drops the state entry, an empty local DB aborts deletions, `--dry-run` logs the plan only, and the TUI confirms plans over five deletions.
- P6: `print_usage()` renders localized `Usage`/`Options`/`Examples` sections with aligned two-column options wrapped to 80 columns, and README.md documents keys, flags, `[ui] middle_width`, `[caldav]`, locale and CalDAV deletion.
- N0: the note box title style is shared via `title_line`; the bottom-right `app_name()` footer is omitted when its display width exceeds the box interior.
- N1: the first note line is a notification only when `!<value>` parses through the shared duration parser; a notification-only note is stored as one line without a trailing newline.
- N0: the note column minimum is 21 cells so the right block (and its footer title) is visible at 80 columns.
- N2: `!` opens a prefilled duration prompt only in events focus with the note column visible; empty input removes the notification line, and both note and event metadata are saved so the worker sees the change.
- N3: note display is built once by `wrap_display_note`, which takes the notification header/rule from `render_note` and then wraps the body; mouse selection and scrolling use the same wrapped lines, so only body text is selectable.
- N4: `[notify] command` defaults to empty (disabled); like calcurse's `notification.command`, the string is a raw shell command run via `sh -c` with stdio redirected and no appointment placeholder substitution, so the first-run template shows a fixed `notify-send` example.
- N5: the detached worker parks for at most 1 s, fires due reminders via `sh -c` with null stdio in a child session, keeps fired `(identity, start, notify)` keys in memory, skips times older than 60 s, and stops on SIGTERM from `--stop-worker`; a test-only parser adds seconds for worker tests.
- N6: the TUI probes `worker.lock` non-blocking and spawns `<exe> --worker` in a new session with null stdio only when `notify.command` is set; the worker itself also takes the lock non-blocking, writes its PID, and keeps the lock for life.
- N7: the worker snapshots `(mtime, size)` of `apts` and `notes/` once per loop and reloads on any change, pruning fired keys whose `(identity, start, notify)` no longer exists so edited events do not re-fire others; all event/note writers already go through atomic rename (`Db::commit`/`meta::save`/`notes::save_note`).
- N8: README (60 lines) documents `!` notifications, note format, `[notify] command`, worker lifecycle and `--stop-worker`; usage lists `--stop-worker` in en/ru and hides `--worker`.
- FIX root cause: note filenames were derived from mutable event tokens (`apt-<index>` / all-day id), so an event without a note could resolve to a file already owned by another event when indexes shifted or stale references remained.
- FIX: notes are stored as one UUID v4-named file per event; legacy names are split and migrated once on startup with a `backup-<unix_time>/` copy.
- T4: worker message is `HH:MM summary` plus a 200-character body; command runs via `sh -c` with `{}`/`{message}` placeholder quoting and `NOTIFY_MESSAGE`, `EVENT_TITLE`, `EVENT_START`, `EVENT_NOTE` env vars.
- T5: README documents strict offset grammar, legacy migration, worker message, env vars, placeholder quoting and the updated config example; final fmt/clippy/tests clean.
- FIX2 root cause: fire entries were rebuilt each tick and deduplicated by `(identity, start, offset)` without an explicit per-event pending key, so events with the same fired identity could suppress one another instead of each having its own notification entry.
- O1: the TUI caches `DisplayRow`s keyed by selection, day, width, locale,
  marked keys and `Db` generation; selection probing uses one-day occurrences
  and rendering materializes only visible rows (`ui::render` 18 -> 0.6 ms at
  10k, navigation+draw 51 -> 17 ms).
- O2: legacy notification migration reads only an 8-byte prefix per note and
  reads the full file only when a `!HH:MM` rewrite is needed.
- S1: legacy migration backups are `0700` directories with `0600` files copied
  through `create_new`; worker `{}`/`{message}` substitution is single-pass so
  inserted message text is never rescanned.
- F1: first-run config template now includes an active `[notify]` block with the recommended `notify-send` command; `--worker` on missing config creates the template and reports it instead of exiting silently, and reports an empty `[notify] command`; CLI errors preserve multiline usage output.
