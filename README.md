# ratcal

Terminal calendar (Rust, ratatui): events, notes, iCalendar import/export, manual CalDAV sync.
Data: `$XDG_DATA_HOME/ratcal/` (`apts`, `meta.toml`, `notes/`, `caldav-state.toml`).
Config: `$XDG_CONFIG_HOME/ratcal/config.toml`, created as a `0600` template on first use.
Both directories follow the executable name.

## Usage

    ratcal                                      # TUI
    ratcal -i FILE.ics                          # import (VTODO skipped with a report)
    ratcal -x [--all|--id ID...|--date YYYY-MM-DD...] -o FILE.ics
    ratcal -n | --next                          # next appointment within 24 hours
    ratcal --sync [--dry-run]                   # manual CalDAV sync (verbose log)
    ratcal -h | --help
    ratcal -v | --version

Flags: `-i/--import`, `-x/--export`, `--all`, `--id`, `--date`, `-o/--output`, `-n/--next`, `--sync`,
`--dry-run`, `-h/--help`, `-v/--version`. `-x` without a selector exports all events. Recurring
events, notes (`DESCRIPTION`), UIDs and `LAST-MODIFIED` survive round-trips.

## TUI keys

- `Tab` switches calendar/events/note; `q` quits; mouse clicks and wheel work.
- Calendar: `hjkl`/arrows, `t/T` day, `w/W` week, `m/M` month, `y/Y` year, `Ctrl+G` today.
- Events: `a` add, `e` edit, `d` delete, `v`/`Enter` view note, `n` edit note (`$EDITOR`),
  `Space` mark, `i` import, `x` export, `s` sync.
- Forms: `Enter` confirm, `Esc` cancel, `Ctrl+U/K/W` edit the line.

## Configuration

```toml
[ui]
middle_width = 36             # events column: default 36, clamped to 36..=80
[caldav]
url = "https://example.com/dav/calendar/"
username = "user"
password = "secret"           # or password_cmd = "pass show caldav" (takes priority)
verify_tls = true             # false is insecure and logs a warning
```

## Locale and CalDAV sync

The first non-empty of `LC_ALL`, `LC_MESSAGES`, `LANG` picks the UI language: `ru` for Russian,
everything else (including `C`/`POSIX`) for English.

Note column is hidden below 80 columns or when less than 22 columns remain. Sync is manual; conflicts resolve by `LAST-MODIFIED`. A local deletion sends `DELETE`
with `If-Match`; `412` restores the remote version instead, `404` drops the state entry. The
deletion step aborts when the local DB is empty while state is non-empty, `--dry-run` prints the
plan only, and the TUI asks for confirmation before deleting more than 5 events.
