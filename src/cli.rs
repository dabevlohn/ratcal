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
}

pub fn usage() -> String {
    let locale = crate::i18n::current();
    let usage = crate::i18n::trf(
        locale,
        crate::i18n::Key::UsageLine,
        &[&crate::app::app_name()],
    );
    format!(
        "{usage}\n\
  -i FILE        {import}\n\
  -x             {export}\n\
  --all          {all}\n\
  --id ID        {id}\n\
  --date DATE    {date}\n\
  -o FILE        {output}\n\
  -n, --next     {next}\n\
  --sync         {sync}\n\
  -h, --help     {help}\n\
  -v, --version  {version}\n",
        import = crate::i18n::tr(locale, crate::i18n::Key::UsageImport),
        export = crate::i18n::tr(locale, crate::i18n::Key::UsageExport),
        all = crate::i18n::tr(locale, crate::i18n::Key::UsageAll),
        id = crate::i18n::tr(locale, crate::i18n::Key::UsageId),
        date = crate::i18n::tr(locale, crate::i18n::Key::UsageDate),
        output = crate::i18n::tr(locale, crate::i18n::Key::UsageOutput),
        next = crate::i18n::tr(locale, crate::i18n::Key::UsageNext),
        sync = crate::i18n::tr(locale, crate::i18n::Key::UsageSync),
        help = crate::i18n::tr(locale, crate::i18n::Key::UsageHelp),
        version = crate::i18n::tr(locale, crate::i18n::Key::UsageVersion),
    )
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
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        match arg.as_str() {
            "-h" | "--help" => help = true,
            "-v" | "--version" => version = true,
            "-n" | "--next" => next_flag = true,
            "--sync" => sync_flag = true,
            "--dry-run" => dry_run = true,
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
            _ => bail!("{}", tf(Key::CliUnknownOption, &[arg, &usage()])),
        }
        i += 1;
    }
    if help {
        return Ok(Command::Help);
    }
    if version {
        return Ok(Command::Version);
    }
    let modes = [import.is_some(), export, next_flag, sync_flag]
        .into_iter()
        .filter(|v| *v)
        .count();
    if modes > 1 {
        bail!("{}", t(Key::CliModesExclusive));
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
    if !matches!(&command, Command::Help | Command::Version) {
        crate::config::ensure_default()?;
    }
    match command {
        Command::Tui => unreachable!("TUI handled by main"),
        Command::Help => {
            print!("{}", usage());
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
}
