# ratcal

Terminal calendar (Rust, ratatui): events, notes, reminders, iCalendar import/export, manual CalDAV sync.
Data: `$XDG_DATA_HOME/ratcal/` (`apts`, `meta.toml`, `notes/`, `caldav-state.toml`, `worker.lock`).
Notes live in `notes/` as one UUID-named file per event.
Config: `$XDG_CONFIG_HOME/ratcal/config.toml`, created as a `0600` template on first use.
Both directories follow the executable name.

## Usage

    ratcal                                      # TUI
    ratcal -i FILE.ics                          # import (VTODO skipped with a report)
    ratcal -x [--all|--id ID...|--date YYYY-MM-DD...] -o FILE.ics
    ratcal -n | --next                          # next appointment within 24 hours
    ratcal --sync [--dry-run]                   # manual CalDAV sync (verbose log)
    ratcal --stop-worker                        # stop the notification worker
    ratcal -h | --help
    ratcal -v | --version

Flags: `-i/--import`, `-x/--export`, `--all`, `--id`, `--date`, `-o/--output`, `-n/--next`, `--sync`,
`--dry-run`, `--stop-worker`, `-h/--help`, `-v/--version`. `-x` without a selector exports all events.
Recurring events, notes (`DESCRIPTION`), UIDs and `LAST-MODIFIED` survive round-trips.

## TUI keys

- `Tab` switches calendar/events/note; `q` quits; mouse clicks and wheel work.
- Calendar: `hjkl`/arrows, `t/T` day, `w/W` week, `m/M` month, `y/Y` year, `Ctrl+G` today.
- Events: `a` add, `e` edit, `d` delete, `v`/`Enter` view note, `n` edit note (`$EDITOR`), `!` notify,
  `Space` mark, `i` import, `x` export, `s` sync.
- Forms: `Enter` confirm, `Esc` cancel, `Ctrl+U/K/W` edit the line.

## Reminders and configuration

A note whose first line is `!<value>` notifies `<value>` before the event start; `<value>` accepts
only `<H>h`, `<M>m` or `<H>h<M>m` (`H` 0..=48, `M` 0..=59) and is stored canonically (`!1h2m`).
`!` sets it, empty input removes the line while keeping the body; old `!HH:MM` lines migrate on
startup. The notification message is `<HH:MM> <description>`, then the note body up to 200 chars.
Commands receive `NOTIFY_MESSAGE` (full message), `EVENT_TITLE`, `EVENT_START` (ISO 8601) and
`EVENT_NOTE` (body only); a `{}` or `{message}` placeholder expands to the single-quoted message.
The note view shows the label, rule, then body; recurring occurrences expand 24 h.

```toml
[ui]
middle_width = 36             # events column: default 36, clamped to 20..=80
[caldav]
url = "https://example.com/dav/calendar/"
username = "user"
password = "secret"           # or password_cmd = "pass show caldav" (takes priority)
verify_tls = true             # false is insecure and logs a warning
[notify]
command = "notify-send \"$EVENT_TITLE\" \"$NOTIFY_MESSAGE\""  # empty = disabled
```
`[notify] command` is run with `sh -c` (stdio detached) with the message variables above.
The TUI starts one detached `--worker` process (hidden flag) per data directory when `command` is
set; it holds `worker.lock`, survives TUI exit, polls `apts` and `notes/`, and fires each reminder
once. The config is read at worker start, so run `ratcal --stop-worker` after changing it and the
next TUI start respawns the worker.

## Locale and CalDAV sync

The first non-empty of `LC_ALL`, `LC_MESSAGES`, `LANG` picks the UI language (`ru` or English).
The note column is hidden below 80 columns or when less than 21 columns remain. Sync is manual;
conflicts resolve by `LAST-MODIFIED`. A local deletion sends `DELETE` with `If-Match`; `412`
restores the remote version, `404` drops the state entry, and deletions abort when the local DB is
empty while state is non-empty. `--dry-run` prints the plan only; the TUI confirms plans over five.
