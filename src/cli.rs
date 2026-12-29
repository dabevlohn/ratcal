use std::path::PathBuf;

use anyhow::{Result, bail};

use crate::db::Db;
use crate::i18n::{self, Key};
use crate::ics;
use crate::next;
use crate::recurrence::occurrence_dates;

fn t(key: Key) -> &'static str {
    i18n::tr(i18n::current(), key)
}

fn tf(key: Key, args: &[&str]) -> String {
    i18n::trf(i18n::current(), key, args)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportSelect {
    All,
    Ids(Vec<i64>),
    Dates(Vec<chrono::NaiveDate>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Tui,
    Help,
    Version,
    Import { file: PathBuf },
    Export { select: ExportSelect, out: PathBuf },
    Next,
    Sync { dry_run: bool },
    Worker,
    StopWorker,
}

const USAGE_WIDTH: usize = 80;

fn wrap_line(prefix: &str, text: &str, width: usize) -> Vec<String> {
    let prefix_len = prefix.chars().count();
    let avail = width.saturating_sub(prefix_len).max(1);
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut current_len = 0usize;
    for word in text.split_whitespace() {
        let word_len = word.chars().count();
        if current_len > 0 && current_len + 1 + word_len <= avail {
            current.push(' ');
            current.push_str(word);
            current_len += 1 + word_len;
            continue;
        }
        if current_len > 0 {
            lines.push(format!("{prefix}{current}"));
            current.clear();
        }
        if word_len <= avail {
            current.push_str(word);
            current_len = word_len;
        } else {
            let chars: Vec<char> = word.chars().collect();
            let mut start = 0usize;
            while start + avail < chars.len() {
                let chunk: String = chars[start..start + avail].iter().collect();
                lines.push(format!("{prefix}{chunk}"));
                start += avail;
            }
            current = chars[start..].iter().collect();
            current_len = chars.len() - start;
        }
    }
    if current_len > 0 || text.trim().is_empty() {
        lines.push(format!("{prefix}{current}"));
    }
    lines
}

/// Render the full help text (sections, aligned option columns, wrapped to 80
/// columns) in the active locale.
pub fn print_usage() -> String {
    usage_for(i18n::current())
}

fn usage_for(locale: i18n::Locale) -> String {
    let app = crate::app::app_name();
    let mut out = String::new();

    out.push_str(i18n::tr(locale, Key::UsageHeading));
    out.push('\n');
    let invocation = i18n::trf(locale, Key::UsageInvocation, &[&app]);
    for line in wrap_line("  ", &invocation, USAGE_WIDTH) {
        out.push_str(&line);
        out.push('\n');
    }
    out.push('\n');

    out.push_str(i18n::tr(locale, Key::UsageOptionsHeading));
    out.push('\n');
    let options: [(&str, Key); 12] = [
        ("-i, --import FILE", Key::UsageImport),
        ("-x, --export", Key::UsageExport),
        ("--all", Key::UsageAll),
        ("--id ID...", Key::UsageId),
        ("--date DATE...", Key::UsageDate),
        ("-o, --output FILE", Key::UsageOutput),
        ("-n, --next", Key::UsageNext),
        ("--sync", Key::UsageSync),
        ("--dry-run", Key::UsageDryRun),
        ("--stop-worker", Key::UsageStopWorker),
        ("-h, --help", Key::UsageHelp),
        ("-v, --version", Key::UsageVersion),
    ];
    let max_flag = options
        .iter()
        .map(|(flag, _)| flag.chars().count())
        .max()
        .unwrap_or(0);
    let desc_col = 2 + max_flag + 2;
    for (flag, key) in options {
        let flag_len = flag.chars().count();
        let padding = " ".repeat(desc_col - 2 - flag_len);
        let first_prefix = format!("  {flag}{padding}");
        let continuation = " ".repeat(desc_col);
        let description = i18n::tr(locale, key);
        let description_width = USAGE_WIDTH.saturating_sub(desc_col);
        for (index, line) in wrap_line("", description, description_width)
            .into_iter()
            .enumerate()
        {
            if index == 0 {
                out.push_str(&first_prefix);
            } else {
                out.push_str(&continuation);
            }
            out.push_str(&line);
            out.push('\n');
        }
    }
    out.push('\n');

    out.push_str(i18n::tr(locale, Key::UsageExamplesHeading));
    out.push('\n');
    let examples = [
        app.clone(),
        format!("{app} -i events.ics"),
        format!("{app} -x -o events.ics"),
        format!("{app} --sync --dry-run"),
        format!("{app} -n"),
    ];
    for example in examples {
        for line in wrap_line("  ", &example, USAGE_WIDTH) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    out
}

fn parse_date_arg(value: &str) -> Result<chrono::NaiveDate> {
    let locale = crate::i18n::current();
    let invalid = || {
        anyhow::anyhow!(
            "{}",
            crate::i18n::trf(locale, crate::i18n::Key::CliInvalidDate, &[value])
        )
    };
    let mut parts = value.split('-');
    let y: i32 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(invalid)?;
    let m: u32 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(invalid)?;
    let d: u32 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(invalid)?;
    if parts.next().is_some() {
        return Err(invalid());
    }
    chrono::NaiveDate::from_ymd_opt(y, m, d).ok_or_else(invalid)
}

pub fn parse_args(args: &[String]) -> Result<Command> {
    if args.is_empty() {
        return Ok(Command::Tui);
    }
    let mut import: Option<PathBuf> = None;
    let mut export = false;
    let mut out: Option<PathBuf> = None;
    let mut all = false;
    let mut ids = Vec::new();
    let mut dates = Vec::new();
    let mut next_flag = false;
    let mut sync_flag = false;
    let mut dry_run = false;
    let mut help = false;
    let mut version = false;
    let mut worker_flag = false;
    let mut stop_worker = false;
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        match arg.as_str() {
            "-h" | "--help" => help = true,
            "-v" | "--version" => version = true,
            "-n" | "--next" => next_flag = true,
            "--sync" => sync_flag = true,
            "--dry-run" => dry_run = true,
            "--worker" => worker_flag = true,
            "--stop-worker" => stop_worker = true,
            "-i" | "--import" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    bail!("{}", tf(Key::CliOptionNeedsFile, &[arg]));
                };
                import = Some(PathBuf::from(v));
            }
            "-x" | "--export" => export = true,
            "--all" => all = true,
            "-o" | "--output" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    bail!("{}", tf(Key::CliOptionNeedsFile, &[arg]));
                };
                out = Some(PathBuf::from(v));
            }
            "--id" => {
                let mut consumed = false;
                while i + 1 < args.len() && !args[i + 1].starts_with('-') {
                    i += 1;
                    let id: i64 = args[i]
                        .parse()
                        .map_err(|_| anyhow::anyhow!("{}", tf(Key::CliInvalidId, &[&args[i]])))?;
                    ids.push(id);
                    consumed = true;
                }
                if !consumed {
                    bail!("{}", tf(Key::CliOptionNeedsValue, &["--id"]));
                }
            }
            "--date" => {
                let mut consumed = false;
                while i + 1 < args.len() && !args[i + 1].starts_with('-') {
                    i += 1;
                    dates.push(parse_date_arg(&args[i])?);
                    consumed = true;
                }
                if !consumed {
                    bail!("{}", tf(Key::CliOptionNeedsValue, &["--date"]));
                }
            }
            _ if arg.starts_with("--id=") => {
                let v = &arg[5..];
                ids.push(
                    v.parse()
                        .map_err(|_| anyhow::anyhow!("{}", tf(Key::CliInvalidId, &[v])))?,
                );
            }
            _ if arg.starts_with("--date=") => {
                dates.push(parse_date_arg(&arg[7..])?);
            }
            _ => bail!("{}", tf(Key::CliUnknownOption, &[arg, &print_usage()])),
        }
        i += 1;
    }
    if help {
        return Ok(Command::Help);
    }
    if version {
        return Ok(Command::Version);
    }
    let modes = [
        import.is_some(),
        export,
        next_flag,
        sync_flag,
        worker_flag,
        stop_worker,
    ]
    .into_iter()
    .filter(|v| *v)
    .count();
    if modes > 1 {
        bail!("{}", t(Key::CliModesExclusive));
    }
    if worker_flag {
        return Ok(Command::Worker);
    }
    if stop_worker {
        return Ok(Command::StopWorker);
    }
    if let Some(file) = import {
        return Ok(Command::Import { file });
    }
    if export {
        let selectors = (all as usize) + (!ids.is_empty() as usize) + (!dates.is_empty() as usize);
        if selectors > 1 {
            bail!("{}", t(Key::CliSelectorsExclusive));
        }
        let select = if !ids.is_empty() {
            ExportSelect::Ids(ids)
        } else if !dates.is_empty() {
            ExportSelect::Dates(dates)
        } else {
            ExportSelect::All
        };
        let out = out.ok_or_else(|| anyhow::anyhow!("{}", t(Key::CliExportNeedsOutput)))?;
        return Ok(Command::Export { select, out });
    }
    if out.is_some() {
        bail!("{}", t(Key::CliOutputNeedsExport));
    }
    if dry_run && !sync_flag {
        bail!("{}", t(Key::CliDryRunNeedsSync));
    }
    if next_flag {
        return Ok(Command::Next);
    }
    if sync_flag {
        return Ok(Command::Sync { dry_run });
    }
    Ok(Command::Tui)
}

pub fn export_indices(db: &Db, select: &ExportSelect) -> Vec<usize> {
    match select {
        ExportSelect::All => (0..db.events().len()).collect(),
        ExportSelect::Ids(ids) => db
            .events()
            .iter()
            .enumerate()
            .filter_map(|(i, event)| match event.kind {
                crate::model::ItemKind::AllDay { id } if ids.contains(&id) => Some(i),
                _ => None,
            })
            .collect(),
        ExportSelect::Dates(dates) => db
            .events()
            .iter()
            .enumerate()
            .filter_map(|(i, event)| {
                dates
                    .iter()
                    .any(|date| !occurrence_dates(event, *date, *date).is_empty())
                    .then_some(i)
            })
            .collect(),
    }
}

pub fn run_command(command: Command) -> Result<()> {
    if !matches!(&command, Command::Help | Command::Version | Command::Worker) {
        crate::config::ensure_default()?;
    }
    match command {
        Command::Tui => unreachable!("TUI handled by main"),
        Command::Help => {
            print!("{}", print_usage());
            Ok(())
        }
        Command::Version => {
            println!("{} {}", crate::app::app_name(), env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Command::Import { file } => {
            let text = std::fs::read_to_string(&file).map_err(|err| {
                anyhow::anyhow!(
                    "{}",
                    tf(
                        Key::CliReadFile,
                        &[&file.display().to_string(), &err.to_string()]
                    )
                )
            })?;
            let mut db = Db::open_default()?;
            let summary = ics::import_into_db(&mut db, &text)?;
            print!("{}", crate::ui::sanitize_terminal(&summary.report()));
            Ok(())
        }
        Command::Export { select, out } => {
            let mut db = Db::open_default()?;
            let indices = export_indices(&db, &select);
            ics::export_to_file(&mut db, &indices, &out)
        }
        Command::Next => {
            let db = Db::open_default()?;
            let now = chrono::Local::now().naive_local();
            print!(
                "{}",
                next::format_next_locale(
                    now,
                    next::next_appointment(&db, now),
                    crate::i18n::current()
                )
            );
            Ok(())
        }
        Command::Sync { dry_run } => crate::caldav::run_cli_sync(dry_run),
        Command::Worker => crate::worker::run_worker(),
        Command::StopWorker => crate::worker::stop_worker(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_cli_modes_and_rejects_conflicts() {
        assert_eq!(parse_args(&args(&[])).unwrap(), Command::Tui);
        assert_eq!(
            parse_args(&args(&["-i", "in.ics"])).unwrap(),
            Command::Import {
                file: PathBuf::from("in.ics")
            }
        );
        assert_eq!(
            parse_args(&args(&["-x", "--id", "1", "2", "-o", "out.ics"])).unwrap(),
            Command::Export {
                select: ExportSelect::Ids(vec![1, 2]),
                out: PathBuf::from("out.ics")
            }
        );
        assert_eq!(
            parse_args(&args(&["-x", "--date", "2026-12-24", "-o", "out.ics"])).unwrap(),
            Command::Export {
                select: ExportSelect::Dates(vec![
                    chrono::NaiveDate::from_ymd_opt(2026, 12, 24).unwrap()
                ]),
                out: PathBuf::from("out.ics")
            }
        );
        assert!(parse_args(&args(&["-x"])).is_err());
        assert!(parse_args(&args(&["-x", "--all", "--date", "2026-12-24", "-o", "a"])).is_err());
        assert!(parse_args(&args(&["-n", "--sync"])).is_err());
        assert_eq!(parse_args(&args(&["-n"])).unwrap(), Command::Next);
    }

    #[test]
    fn usage_sections_columns_and_width_in_both_locales() {
        for (locale, usage_heading, options_heading, examples_heading, flag_word) in [
            (
                i18n::Locale::En,
                "Usage",
                "Options",
                "Examples",
                "import events",
            ),
            (
                i18n::Locale::Ru,
                "Использование",
                "Параметры",
                "Примеры",
                "импортировать события",
            ),
        ] {
            let text = usage_for(locale);
            assert!(
                text.lines().all(|line| line.chars().count() <= 80),
                "{text}"
            );
            assert!(text.lines().any(|line| line == usage_heading), "{text}");
            assert!(text.lines().any(|line| line == options_heading), "{text}");
            assert!(text.lines().any(|line| line == examples_heading), "{text}");
            let option_lines: Vec<&str> = text
                .lines()
                .skip_while(|line| *line != options_heading)
                .skip(1)
                .take_while(|line| !line.is_empty())
                .collect();
            let desc_col = option_lines
                .iter()
                .find(|line| line.starts_with("  -i, --import FILE"))
                .and_then(|line| line.find(flag_word))
                .unwrap();
            for label in [
                "-i, --import FILE",
                "-x, --export",
                "--all",
                "--id ID...",
                "--date DATE...",
                "-o, --output FILE",
                "-n, --next",
                "--sync",
                "--dry-run",
                "--stop-worker",
                "-h, --help",
                "-v, --version",
            ] {
                let line = option_lines
                    .iter()
                    .find(|line| line.starts_with(&format!("  {label} ")))
                    .unwrap_or_else(|| panic!("missing option {label} in {text}"));
                let desc_start = line
                    .char_indices()
                    .skip_while(|(index, _)| *index < desc_col - 2)
                    .find(|(_, ch)| !ch.is_whitespace())
                    .map(|(index, _)| index)
                    .unwrap();
                assert_eq!(
                    line.chars().take(desc_start).count(),
                    desc_col,
                    "option description not aligned: {line:?}"
                );
            }
            assert!(text.contains(flag_word), "{text}");
            assert!(
                text.lines().any(|line| line.starts_with("  ")
                    && line.trim().starts_with(&crate::app::app_name())),
                "{text}"
            );
        }
    }

    #[test]
    fn unknown_option_error_includes_wrapped_usage() {
        let err = parse_args(&args(&["--bogus"])).unwrap_err().to_string();
        assert!(err.contains("--bogus"), "{err}");
        assert!(err.contains(&print_usage()), "{err}");
    }
}
