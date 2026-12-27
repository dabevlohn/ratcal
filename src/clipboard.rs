use std::env;
use std::io::{self, Write};
use std::process::{Command, Stdio};

use crossterm::clipboard::CopyToClipboard;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardBackend {
    Wayland,
    Xclip,
    Xsel,
    Osc52,
}

#[derive(Debug, PartialEq, Eq)]
enum NativeError {
    Unavailable,
    Failed(String),
}

/// Copy text to the system clipboard.
///
/// Native clipboard helpers are preferred when the corresponding display
/// environment is available; OSC 52 is used as a fallback (and for remote
/// sessions where no local display helper is available).
pub fn copy_text(text: &str) -> Result<ClipboardBackend, String> {
    let wayland = env::var("WAYLAND_DISPLAY").ok().filter(|v| !v.is_empty());
    let x11 = env::var("DISPLAY").ok().filter(|v| !v.is_empty());
    copy_with(
        text,
        wayland.as_deref(),
        x11.as_deref(),
        run_native,
        |text| write_osc52(&mut io::stdout(), text).map_err(|err| err.to_string()),
    )
}

fn copy_with<F, G>(
    text: &str,
    wayland_display: Option<&str>,
    display: Option<&str>,
    mut run_native: F,
    mut write_osc52: G,
) -> Result<ClipboardBackend, String>
where
    F: FnMut(&str, &[&str], &str) -> Result<(), NativeError>,
    G: FnMut(&str) -> Result<(), String>,
{
    let mut errors = Vec::new();
    if wayland_display.is_some() {
        match run_native("wl-copy", &[], text) {
            Ok(()) => return Ok(ClipboardBackend::Wayland),
            Err(NativeError::Unavailable) => {}
            Err(NativeError::Failed(err)) => errors.push(err),
        }
    }
    if display.is_some() {
        match run_native("xclip", &["-selection", "clipboard"], text) {
            Ok(()) => return Ok(ClipboardBackend::Xclip),
            Err(NativeError::Unavailable) => {}
            Err(NativeError::Failed(err)) => errors.push(err),
        }
        match run_native("xsel", &["--clipboard", "--input"], text) {
            Ok(()) => return Ok(ClipboardBackend::Xsel),
            Err(NativeError::Unavailable) => {}
            Err(NativeError::Failed(err)) => errors.push(err),
        }
    }
    match write_osc52(text) {
        Ok(()) => Ok(ClipboardBackend::Osc52),
        Err(err) => {
            errors.push(format!("OSC 52: {err}"));
            Err(errors.join("; "))
        }
    }
}

fn run_native(program: &str, args: &[&str], text: &str) -> Result<(), NativeError> {
    let mut child = match Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(NativeError::Unavailable),
        Err(err) => return Err(NativeError::Failed(format!("{program}: {err}"))),
    };
    if let Some(mut stdin) = child.stdin.take()
        && let Err(err) = stdin.write_all(text.as_bytes())
    {
        let _ = child.wait();
        return Err(NativeError::Failed(format!("{program}: {err}")));
    }
    let output = child
        .wait_with_output()
        .map_err(|err| NativeError::Failed(format!("{program}: {err}")))?;
    if output.status.success() {
        Ok(())
    } else {
        let message = String::from_utf8_lossy(&output.stderr);
        let message = message.trim();
        if message.is_empty() {
            Err(NativeError::Failed(format!(
                "{}: {}",
                program,
                crate::i18n::trf(
                    crate::i18n::current(),
                    crate::i18n::Key::ErrClipboardProcess,
                    &[&output.status.to_string()],
                )
            )))
        } else {
            Err(NativeError::Failed(format!("{program}: {message}")))
        }
    }
}

fn write_osc52<W: Write>(writer: &mut W, text: &str) -> io::Result<()> {
    crossterm::execute!(writer, CopyToClipboard::to_clipboard_from(text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_wayland_is_preferred_and_receives_text_via_stdin() {
        let mut calls = Vec::new();
        let backend = copy_with(
            "текст",
            Some("wayland-0"),
            Some(":0"),
            |program, args, text| {
                calls.push((program.to_string(), args.join(" "), text.to_string()));
                Ok(())
            },
            |_| panic!("OSC 52 must not be used when wl-copy succeeds"),
        )
        .unwrap();
        assert_eq!(backend, ClipboardBackend::Wayland);
        assert_eq!(
            calls,
            vec![("wl-copy".into(), String::new(), "текст".into())]
        );
    }

    #[test]
    fn xclip_then_xsel_fallback_order() {
        let mut calls = Vec::new();
        let backend = copy_with(
            "abc",
            None,
            Some(":0"),
            |program, args, text| {
                calls.push((program.to_string(), args.join(" "), text.to_string()));
                match program {
                    "xclip" => Err(NativeError::Unavailable),
                    "xsel" => Ok(()),
                    other => panic!("unexpected command {other}"),
                }
            },
            |_| panic!("OSC 52 must not be used when xsel succeeds"),
        )
        .unwrap();
        assert_eq!(backend, ClipboardBackend::Xsel);
        assert_eq!(
            calls,
            vec![
                ("xclip".into(), "-selection clipboard".into(), "abc".into()),
                ("xsel".into(), "--clipboard --input".into(), "abc".into()),
            ]
        );
    }

    #[test]
    fn failed_native_helpers_fall_back_to_osc52() {
        let mut calls = Vec::new();
        let mut osc52 = None;
        let backend = copy_with(
            "fallback",
            Some("wayland-0"),
            Some(":0"),
            |program, _, _| {
                calls.push(program.to_string());
                Err(NativeError::Failed(format!("{program}: отказ")))
            },
            |text| {
                osc52 = Some(text.to_string());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(backend, ClipboardBackend::Osc52);
        assert_eq!(calls, vec!["wl-copy", "xclip", "xsel"]);
        assert_eq!(osc52.as_deref(), Some("fallback"));
    }

    #[test]
    fn no_display_tools_and_osc52_failure_reports_reason() {
        let result = copy_with(
            "x",
            None,
            None,
            |_, _, _| panic!("no native command expected"),
            |_| Err("запись не удалась".into()),
        );
        assert_eq!(result, Err("OSC 52: запись не удалась".into()));
    }

    #[test]
    fn osc52_sequence_contains_base64_payload() {
        let mut out = Vec::new();
        write_osc52(&mut out, "Hi").unwrap();
        assert_eq!(out, b"\x1b]52;c;SGk=\x1b\\");
    }
}
