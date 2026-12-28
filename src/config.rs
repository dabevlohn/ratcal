use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::i18n::{self, Key};

fn t(key: Key) -> &'static str {
    i18n::tr(i18n::current(), key)
}

fn tf(key: Key, args: &[&str]) -> String {
    i18n::trf(i18n::current(), key, args)
}

fn template() -> String {
    format!(
        "# {} configuration\n\
# [caldav]\n\
# url = \"https://example.com/caldav/calendar/\"\n\
# username = \"user\"\n\
# password = \"secret\"\n\
# password_cmd = \"pass show caldav\"\n\
# verify_tls = true\n\
# [ui]\n\
# middle_width = 36\n\
# [notify]\n\
# command = \"notify-send \\\"$EVENT_TITLE\\\" \\\"$NOTIFY_MESSAGE\\\"\"\n",
        crate::app::app_name()
    )
}

#[derive(Debug, Clone, Deserialize)]
struct RawConfig {
    #[serde(default)]
    caldav: Option<RawCaldav>,
    #[serde(default)]
    ui: Option<RawUi>,
    #[serde(default)]
    notify: Option<RawNotify>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawNotify {
    #[serde(default)]
    command: String,
}

#[derive(Debug, Clone, Deserialize)]
struct RawUi {
    #[serde(default = "default_middle_width")]
    middle_width: u16,
}

fn default_middle_width() -> u16 {
    crate::ui::DEFAULT_MIDDLE_WIDTH
}

#[derive(Debug, Clone, Deserialize)]
struct RawCaldav {
    url: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    password_cmd: Option<String>,
    #[serde(default = "default_verify_tls")]
    verify_tls: bool,
}

fn default_verify_tls() -> bool {
    true
}

#[derive(Clone)]
pub struct CaldavConfig {
    pub url: String,
    pub username: String,
    pub password: Option<String>,
    pub password_cmd: Option<String>,
    pub verify_tls: bool,
}

impl fmt::Debug for CaldavConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CaldavConfig")
            .field("url", &self.url)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field(
                "password_cmd",
                &self.password_cmd.as_ref().map(|_| "<redacted>"),
            )
            .field("verify_tls", &self.verify_tls)
            .finish()
    }
}

impl CaldavConfig {
    pub fn password(&self) -> Result<String> {
        if let Some(cmd) = self
            .password_cmd
            .as_deref()
            .filter(|c| !c.trim().is_empty())
        {
            let output = Command::new("sh")
                .arg("-c")
                .arg(cmd)
                .output()
                .with_context(|| t(Key::ConfigPasswordCmdRun))?;
            if !output.status.success() {
                let status = output.status.to_string();
                bail!("{}", tf(Key::ConfigPasswordCmdFailed, &[&status]));
            }
            let text =
                String::from_utf8(output.stdout).with_context(|| t(Key::ConfigPasswordCmdUtf8))?;
            let first = text.lines().next().unwrap_or("").trim_end_matches('\r');
            if first.is_empty() {
                bail!("{}", t(Key::ConfigPasswordCmdEmpty));
            }
            return Ok(first.to_string());
        }
        if let Some(password) = &self.password {
            return Ok(password.clone());
        }
        Ok(String::new())
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub caldav: Option<CaldavConfig>,
    pub middle_width: u16,
    pub notify_command: String,
}

/// Per-application configuration directory under the platform config root.
pub fn config_dir() -> Result<PathBuf> {
    let base = dirs::config_dir().context("could not determine the user config directory")?;
    Ok(base.join(crate::app::app_name()))
}

/// Per-application data directory under the platform data root.
pub fn data_dir() -> Result<PathBuf> {
    let base = dirs::data_dir().context("could not determine the user data directory")?;
    Ok(base.join(crate::app::app_name()))
}

pub fn default_config_path() -> Result<PathBuf> {
    Ok(config_dir()?.join("config.toml"))
}

/// Create the configuration directory and commented template if they do not
/// exist yet. Intended for the first invocation of any operational command.
pub fn ensure_default() -> Result<PathBuf> {
    let path = default_config_path()?;
    if !path.exists() {
        create_template(&path)?;
    }
    Ok(path)
}

fn ensure_private(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .with_context(|| tf(Key::ConfigPermissions, &[&path.display().to_string()]))?;
    }
    Ok(())
}

pub fn create_template(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .with_context(|| tf(Key::ConfigCreateDir, &[&parent.display().to_string()]))?;
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .with_context(|| tf(Key::ConfigCreate, &[&path.display().to_string()]))?;
    file.write_all(template().as_bytes())?;
    file.sync_all()?;
    ensure_private(path)?;
    Ok(())
}

pub fn load_from(path: &Path) -> Result<Config> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            create_template(path)?;
            bail!("{}", tf(Key::ConfigCreated, &[&path.display().to_string()]));
        }
        Err(err) => {
            return Err(err).with_context(|| tf(Key::ConfigRead, &[&path.display().to_string()]));
        }
    };
    ensure_private(path)?;
    let raw: RawConfig = toml::from_str(&text)
        .with_context(|| tf(Key::ConfigParse, &[&path.display().to_string()]))?;
    let caldav = raw
        .caldav
        .map(|c| {
            if c.url.trim().is_empty() {
                bail!("{}", t(Key::ConfigUrlEmpty));
            }
            Ok(CaldavConfig {
                url: c.url,
                username: c.username,
                password: c.password,
                password_cmd: c.password_cmd,
                verify_tls: c.verify_tls,
            })
        })
        .transpose()?;
    let middle_width = raw
        .ui
        .map(|ui| ui.middle_width)
        .unwrap_or(default_middle_width())
        .clamp(crate::ui::MIN_MIDDLE_WIDTH, crate::ui::MAX_MIDDLE_WIDTH);
    let notify_command = raw.notify.map(|notify| notify.command).unwrap_or_default();
    Ok(Config {
        caldav,
        middle_width,
        notify_command,
    })
}

pub fn load_default() -> Result<Config> {
    load_from(&default_config_path()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_ID: AtomicU64 = AtomicU64::new(0);

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "calendar-config-test-{}-{}-{}",
            name,
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("config.toml")
    }

    #[test]
    fn default_paths_are_scoped_by_executable_name() {
        let name = crate::app::app_name();
        let config = default_config_path().unwrap();
        assert!(config.ends_with(Path::new(&name).join("config.toml")));
        let data = data_dir().unwrap();
        assert!(data.ends_with(&name));
    }

    #[test]
    fn missing_config_creates_commented_template_with_0600() {
        let path = temp_path("template");
        let err = load_from(&path).unwrap_err();
        let prefix = i18n::tr(i18n::current(), Key::ConfigCreated)
            .split("{}")
            .next()
            .unwrap();
        assert!(err.to_string().contains(prefix));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("# [caldav]"));
        assert!(text.contains("# verify_tls = true"));
        assert!(text.contains("# [ui]"));
        assert!(text.contains("# middle_width = 36"));
        assert!(text.contains("# [notify]"));
        assert!(
            text.contains(
                "# command = \"notify-send \\\"$EVENT_TITLE\\\" \\\"$NOTIFY_MESSAGE\\\"\""
            )
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn parses_config_and_resolves_password_cmd_first_line() {
        let path = temp_path("parse");
        fs::write(
            &path,
            "[caldav]\nurl = \"http://localhost:8080/cal/\"\nusername = \"u\"\npassword = \"ignored\"\npassword_cmd = \"printf 's3cr3t\\\\nsecond\\\\n'\"\nverify_tls = false\n",
        )
        .unwrap();
        let cfg = load_from(&path).unwrap().caldav.unwrap();
        assert_eq!(cfg.url, "http://localhost:8080/cal/");
        assert_eq!(cfg.username, "u");
        assert!(!cfg.verify_tls);
        assert_eq!(cfg.password().unwrap(), "s3cr3t");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn plain_password_and_missing_caldav_section() {
        let path = temp_path("password");
        fs::write(
            &path,
            "[caldav]\nurl = \"https://example.org/dav/\"\nusername = \"u\"\npassword = \"pw\"\n",
        )
        .unwrap();
        let cfg = load_from(&path).unwrap().caldav.unwrap();
        assert!(cfg.verify_tls);
        assert_eq!(cfg.password().unwrap(), "pw");
        fs::write(&path, "").unwrap();
        assert!(load_from(&path).unwrap().caldav.is_none());
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn ui_middle_width_defaults_and_clamps() {
        let path = temp_path("middle-width");
        fs::write(&path, "").unwrap();
        assert_eq!(
            load_from(&path).unwrap().middle_width,
            crate::ui::DEFAULT_MIDDLE_WIDTH
        );
        fs::write(&path, "[ui]\nmiddle_width = 80\n").unwrap();
        assert_eq!(load_from(&path).unwrap().middle_width, 80);
        fs::write(&path, "[ui]\nmiddle_width = 200\n").unwrap();
        assert_eq!(load_from(&path).unwrap().middle_width, 80);
        fs::write(&path, "[ui]\nmiddle_width = 3\n").unwrap();
        assert_eq!(
            load_from(&path).unwrap().middle_width,
            crate::ui::MIN_MIDDLE_WIDTH
        );
        assert_eq!(load_from(&path).unwrap().middle_width, 36);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn notify_command_defaults_to_empty_and_parses_section() {
        let path = temp_path("notify");
        fs::write(&path, "").unwrap();
        assert_eq!(load_from(&path).unwrap().notify_command, "");
        fs::write(&path, "[notify]\n").unwrap();
        assert_eq!(load_from(&path).unwrap().notify_command, "");
        fs::write(&path, "[notify]\ncommand = \"\"\n").unwrap();
        assert_eq!(load_from(&path).unwrap().notify_command, "");
        fs::write(
            &path,
            "[notify]\ncommand = \"notify-send 'Appointment' 'Soon'\"\n",
        )
        .unwrap();
        assert_eq!(
            load_from(&path).unwrap().notify_command,
            "notify-send 'Appointment' 'Soon'"
        );
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn caldav_config_debug_redacts_secrets() {
        let cfg = CaldavConfig {
            url: "https://example.org/dav/".into(),
            username: "u".into(),
            password: Some("s3cr3t".into()),
            password_cmd: Some("pass show caldav".into()),
            verify_tls: true,
        };
        let debug = format!("{cfg:?}");
        assert!(!debug.contains("s3cr3t"));
        assert!(!debug.contains("pass show caldav"));
        assert!(debug.contains("<redacted>"));
    }
}
