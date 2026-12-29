use std::fmt;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OffsetError;

impl fmt::Display for OffsetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid notification offset")
    }
}

impl std::error::Error for OffsetError {}

fn parse_field(value: &str, max: u32) -> Result<u32, OffsetError> {
    if value.is_empty() || value.len() > 2 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(OffsetError);
    }
    let number: u32 = value.parse().map_err(|_| OffsetError)?;
    if number > max {
        return Err(OffsetError);
    }
    Ok(number)
}

fn minutes_duration(minutes: u32) -> Duration {
    Duration::from_secs(u64::from(minutes) * 60)
}

/// Parse the strict notification offset grammar: `Hh`, `Mm` or `HhMm`.
/// Hours are 1-2 digits in `0..=48`, minutes are 1-2 digits in `0..=59`;
/// there are no spaces, signs, colons or uppercase suffixes.
pub fn parse_offset(input: &str) -> Result<Duration, OffsetError> {
    if let Some(h_pos) = input.find('h') {
        let hours = parse_field(&input[..h_pos], 48)?;
        let rest = &input[h_pos + 1..];
        if rest.is_empty() {
            return Ok(minutes_duration(hours * 60));
        }
        let minutes_text = rest.strip_suffix('m').ok_or(OffsetError)?;
        let minutes = parse_field(minutes_text, 59)?;
        return Ok(minutes_duration(hours * 60 + minutes));
    }
    if let Some(minutes_text) = input.strip_suffix('m') {
        let minutes = parse_field(minutes_text, 59)?;
        return Ok(minutes_duration(minutes));
    }
    Err(OffsetError)
}

/// Render an offset as canonical `Hh`, `Mm` or `HhMm` text.
pub fn format_offset(offset: Duration) -> String {
    let total_minutes = offset.as_secs() / 60;
    let hours = total_minutes / 60;
    let minutes = total_minutes % 60;
    if hours > 0 && minutes > 0 {
        format!("{hours}h{minutes}m")
    } else if hours > 0 {
        format!("{hours}h")
    } else {
        format!("{minutes}m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_offsets_and_normalizes_them() {
        let cases = [
            ("0m", "0m"),
            ("0h", "0m"),
            ("0h0m", "0m"),
            ("00h00m", "0m"),
            ("1m", "1m"),
            ("01m", "1m"),
            ("30m", "30m"),
            ("59m", "59m"),
            ("1h", "1h"),
            ("01h", "1h"),
            ("1h0m", "1h"),
            ("1h00m", "1h"),
            ("1h2m", "1h2m"),
            ("01h05m", "1h5m"),
            ("1h59m", "1h59m"),
            ("0h30m", "30m"),
            ("00h30m", "30m"),
            ("48h", "48h"),
            ("48h59m", "48h59m"),
        ];
        for (input, canonical) in cases {
            let parsed = parse_offset(input).unwrap_or_else(|_| panic!("rejected {input:?}"));
            assert_eq!(format_offset(parsed), canonical, "input {input:?}");
            let reparsed = parse_offset(canonical).unwrap();
            assert_eq!(
                format_offset(reparsed),
                canonical,
                "round trip {canonical:?}"
            );
        }
    }

    #[test]
    fn rejects_everything_outside_the_grammar() {
        let rejected = [
            "", "00:15", "15", "1:30", "1h 2m", "2m1h", "1H", "-5m", "1.5h", "90m", "h", "m",
            "1h2", "+1h", "1h-2m", "60m", "1h60m", "49h", "100h", "000m", "1h2m3", "1hh", "1m2m",
            " 1h", "1h ", "1h2m ", "1H2M", "0x1h", "1h2m3m", "1h2h",
        ];
        for input in rejected {
            assert!(parse_offset(input).is_err(), "accepted {input:?}");
        }
    }

    #[test]
    fn formats_canonical_offsets_from_durations() {
        assert_eq!(format_offset(Duration::from_secs(0)), "0m");
        assert_eq!(format_offset(Duration::from_secs(30 * 60)), "30m");
        assert_eq!(format_offset(Duration::from_secs(62 * 60)), "1h2m");
        assert_eq!(format_offset(Duration::from_secs(120 * 60)), "2h");
        assert_eq!(format_offset(Duration::from_secs(48 * 3600)), "48h");
    }
}
