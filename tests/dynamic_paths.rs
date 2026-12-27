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
    fs::copy(env!("CARGO_BIN_EXE_carcurse-ng"), &target).unwrap();
    target
}

fn run_binary(root: &Path, name: &str, args: &[&str]) -> std::process::Output {
    let binary = copied_binary(root, name);
    Command::new(binary)
        .args(args)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("HOME", root.join("home"))
        .env("LC_ALL", "C")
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
