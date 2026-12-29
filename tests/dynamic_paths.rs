#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_ID: AtomicU64 = AtomicU64::new(0);

fn temp_root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "calendar-paths-test-{}-{}-{}",
        name,
        std::process::id(),
        TEST_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn copied_binary(root: &Path, name: &str) -> PathBuf {
    let dir = root.join("bin");
    fs::create_dir_all(&dir).unwrap();
    let target = dir.join(name);
    let current = std::env::current_exe().unwrap();
    let binary = current
        .ancestors()
        .map(|dir| dir.join(env!("CARGO_PKG_NAME")))
        .find(|candidate| candidate.is_file())
        .unwrap();
    fs::copy(binary, &target).unwrap();
    target
}

fn run_binary(root: &Path, name: &str, args: &[&str]) -> std::process::Output {
    run_binary_locale(root, name, args, "C")
}

fn run_binary_locale(root: &Path, name: &str, args: &[&str], locale: &str) -> std::process::Output {
    let binary = copied_binary(root, name);
    Command::new(binary)
        .args(args)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("HOME", root.join("home"))
        .env("LC_ALL", locale)
        .output()
        .unwrap()
}

#[test]
fn named_binaries_create_and_use_distinct_xdg_directories() {
    let root = temp_root("xdg");
    for name in ["carcurse", "other-calendar"] {
        let out = run_binary(&root, name, &["-n"]);
        assert!(
            out.status.success(),
            "{name} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let config = root.join("config").join(name).join("config.toml");
        assert!(config.is_file(), "missing {}", config.display());
        let text = fs::read_to_string(&config).unwrap();
        assert!(text.contains(&format!("# {name} configuration")));
        assert!(text.contains("# [caldav]"));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&config).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    let ics = root.join("one.ics");
    fs::write(
        &ics,
        "BEGIN:VCALENDAR\nVERSION:2.0\nBEGIN:VEVENT\nUID:path-test\nDTSTART:20261224T100000\nDURATION:PT1H\nSUMMARY:Path test\nEND:VEVENT\nEND:VCALENDAR\n",
    )
    .unwrap();
    let out = run_binary(&root, "carcurse", &["-i", ics.to_str().unwrap()]);
    assert!(
        out.status.success(),
        "import failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let data_dir = root.join("data").join("carcurse");
    assert!(data_dir.join("apts").is_file());
    assert!(
        !root
            .join("data")
            .join("other-calendar")
            .join("apts")
            .exists()
    );
    assert!(!root.join("config").join("carcurse").join("apts").exists());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn cli_usage_and_next_follow_the_locale() {
    let root = temp_root("locale");
    let binary = "carcurse";

    let english = run_binary_locale(&root, binary, &["-h"], "C");
    assert!(english.status.success());
    let english = String::from_utf8_lossy(&english.stdout);
    assert!(english.contains("Usage\n  carcurse [OPTIONS]"), "{english}");
    assert!(english.contains("Options\n"), "{english}");
    assert!(english.contains("Examples\n"), "{english}");
    assert!(english.contains("print this help"), "{english}");
    assert!(
        english.lines().all(|line| line.chars().count() <= 80),
        "{english}"
    );

    let russian = run_binary_locale(&root, binary, &["-h"], "ru_RU.UTF-8");
    assert!(russian.status.success());
    let russian = String::from_utf8_lossy(&russian.stdout);
    assert!(
        russian.contains("Использование\n  carcurse [ПАРАМЕТРЫ]"),
        "{russian}"
    );
    assert!(russian.contains("Параметры\n"), "{russian}");
    assert!(russian.contains("Примеры\n"), "{russian}");
    assert!(russian.contains("показать эту справку"), "{russian}");
    assert!(
        russian.lines().all(|line| line.chars().count() <= 80),
        "{russian}"
    );

    let start = chrono::Local::now().naive_local() + chrono::Duration::minutes(5);
    let ics = root.join("next.ics");
    fs::write(
        &ics,
        format!(
            "BEGIN:VCALENDAR\nVERSION:2.0\nBEGIN:VEVENT\nUID:locale-next\nDTSTART:{}\nDURATION:PT30M\nSUMMARY:Locale check\nEND:VEVENT\nEND:VCALENDAR\n",
            start.format("%Y%m%dT%H%M%S")
        ),
    )
    .unwrap();
    let imported = run_binary(&root, binary, &["-i", ics.to_str().unwrap()]);
    assert!(imported.status.success());

    let next_en = run_binary_locale(&root, binary, &["-n"], "C");
    assert!(next_en.status.success());
    let next_en = String::from_utf8_lossy(&next_en.stdout);
    assert!(next_en.starts_with("next appointment:\n   ["), "{next_en}");
    assert!(next_en.contains("Locale check"));

    let next_ru = run_binary_locale(&root, binary, &["-n"], "ru_RU.UTF-8");
    assert!(next_ru.status.success());
    let next_ru = String::from_utf8_lossy(&next_ru.stdout);
    assert!(
        next_ru.starts_with("Следующее мероприятие:\n   ["),
        "{next_ru}"
    );
    assert!(next_ru.contains("Locale check"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn invalid_option_preserves_multiline_usage() {
    let root = temp_root("usage-error");
    let out = run_binary(&root, "carcurse", &["--bogus"]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("unknown option: --bogus\n\nUsage\n  carcurse [OPTIONS]\n"),
        "{stderr}"
    );
    assert!(stderr.contains("\nOptions\n"), "{stderr}");
    assert!(stderr.contains("\nExamples\n"), "{stderr}");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn worker_reports_created_config_and_disabled_notifications() {
    let root = temp_root("worker-config");
    let out = run_binary(&root, "carcurse", &["--worker"]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("configuration file created at"), "{stderr}");
    let config = root.join("config").join("carcurse").join("config.toml");
    let text = fs::read_to_string(&config).unwrap();
    assert!(
        text.contains(
            "[notify]\ncommand = \"notify-send \\\"$EVENT_TITLE\\\" \\\"$NOTIFY_MESSAGE\\\"\""
        ),
        "{text}"
    );

    fs::write(&config, "[notify]\ncommand = \"\"\n").unwrap();
    let out = run_binary(&root, "carcurse", &["--worker"]);
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("notifications are disabled"), "{stdout}");
    let _ = fs::remove_dir_all(root);
}
