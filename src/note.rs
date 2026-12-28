use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span, Text};

use crate::i18n::{self, Key, Locale};
use crate::notify_time::{format_offset, parse_offset};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NoteParts {
    pub notify: Option<String>,
    pub body: String,
}

/// Split a note into its optional notification first line and the remaining
/// body. The first line is a notification only when `parse_offset` accepts
/// its value after `!`; the stored notification value is canonicalized.
pub fn parse_note(text: &str) -> NoteParts {
    let (first, rest) = match text.split_once('\n') {
        Some((first, rest)) => (first.trim_end_matches('\r'), Some(rest)),
        None => (text.trim_end_matches('\r'), None),
    };
    if let Some(value) = first.strip_prefix('!')
        && let Ok(offset) = parse_offset(value)
    {
        return NoteParts {
            notify: Some(format_offset(offset)),
            body: rest.unwrap_or("").to_string(),
        };
    }
    NoteParts {
        notify: None,
        body: text.to_string(),
    }
}

/// Build the on-disk note text from its parts. A notification-only note has
/// exactly one line and no trailing newline.
pub fn build_note(parts: &NoteParts) -> String {
    match &parts.notify {
        Some(value) if parts.body.is_empty() => format!("!{value}"),
        Some(value) => format!("!{value}\n{}", parts.body),
        None => parts.body.clone(),
    }
}

pub fn render_note(parts: &NoteParts, width: usize) -> Text<'static> {
    render_note_for(parts, width, i18n::current())
}

/// Locale-explicit variant used by the TUI so the text follows `App::locale`.
pub fn render_note_for(parts: &NoteParts, width: usize, locale: Locale) -> Text<'static> {
    let mut lines = Vec::new();
    if let Some(value) = &parts.notify {
        lines.push(Line::from(format!(
            "{}: {}",
            i18n::tr(locale, Key::NotifyLabel),
            value
        )));
        lines.push(Line::from(Span::styled(
            "─".repeat(width),
            Style::default().fg(Color::Gray),
        )));
        if !parts.body.is_empty() {
            lines.extend(
                parts
                    .body
                    .split('\n')
                    .map(|line| Line::from(line.trim_end_matches('\r').to_string())),
            );
        }
    } else if !parts.body.is_empty() {
        lines.extend(
            parts
                .body
                .split('\n')
                .map(|line| Line::from(line.trim_end_matches('\r').to_string())),
        );
    }
    Text::from(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(notify: Option<&str>, body: &str) -> NoteParts {
        NoteParts {
            notify: notify.map(str::to_string),
            body: body.to_string(),
        }
    }

    #[test]
    fn parse_and_build_roundtrip_four_cases() {
        let cases = [
            (parts(None, ""), ""),
            (parts(Some("15m"), ""), "!15m"),
            (parts(Some("15m"), "Body\nsecond"), "!15m\nBody\nsecond"),
            (parts(None, "!not-a-time\nBody"), "!not-a-time\nBody"),
        ];
        for (expected, text) in cases {
            let parsed = parse_note(text);
            assert_eq!(parsed, expected, "parse {text:?}");
            assert_eq!(build_note(&parsed), text, "build {text:?}");
        }
        let normalized = parse_note("!01h05m\nBody");
        assert_eq!(normalized.notify.as_deref(), Some("1h5m"));
        assert_eq!(build_note(&normalized), "!1h5m\nBody");
        for invalid in ["!tomorrow\nBody", "!00:15\nBody"] {
            let parsed = parse_note(invalid);
            assert_eq!(parsed.notify, None);
            assert_eq!(parsed.body, invalid);
        }
    }

    #[test]
    fn notification_only_build_has_no_trailing_newline() {
        let note = build_note(&parts(Some("1h"), ""));
        assert_eq!(note, "!1h");
        assert!(!note.ends_with('\n'));
    }

    #[test]
    fn render_without_notification_is_body_only() {
        let text = render_note_for(&parts(None, "First\nSecond"), 10, Locale::En);
        let lines: Vec<String> = text.lines.iter().map(|line| line.to_string()).collect();
        assert_eq!(lines, ["First", "Second"]);
    }

    #[test]
    fn render_with_notification_adds_label_rule_and_body() {
        let text = render_note_for(&parts(Some("15m"), "Body"), 7, Locale::En);
        let lines: Vec<String> = text.lines.iter().map(|line| line.to_string()).collect();
        assert_eq!(lines, ["Notify: 15m", "───────", "Body"]);
        assert_eq!(text.lines[1].spans[0].style.fg, Some(Color::Gray));

        let ru = render_note_for(&parts(Some("15m"), "Body"), 7, Locale::Ru);
        let ru_lines: Vec<String> = ru.lines.iter().map(|line| line.to_string()).collect();
        assert_eq!(ru_lines[0], "Напоминание: 15m");
        assert!(ru_lines[1].chars().all(|c| c == '─'));
    }

    #[test]
    fn render_notify_only_still_has_label_and_rule() {
        let text = render_note_for(&parts(Some("5m"), ""), 3, Locale::En);
        let lines: Vec<String> = text.lines.iter().map(|line| line.to_string()).collect();
        assert_eq!(lines, ["Notify: 5m", "───"]);
    }
}
