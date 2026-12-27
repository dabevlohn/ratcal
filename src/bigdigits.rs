/// Five-row ASCII-art font for decimal digits. Every glyph row has width 3.
pub const DIGITS: [[&str; 5]; 10] = [
    ["███", "█ █", "█ █", "█ █", "███"],
    [" █ ", "██ ", " █ ", " █ ", "███"],
    ["███", "  █", "███", "█  ", "███"],
    ["███", "  █", "███", "  █", "███"],
    ["█ █", "█ █", "███", "  █", "  █"],
    ["███", "█  ", "███", "  █", "███"],
    ["███", "█  ", "███", "█ █", "███"],
    ["███", "  █", "  █", "  █", "  █"],
    ["███", "█ █", "███", "█ █", "███"],
    ["███", "█ █", "███", "  █", "███"],
];

pub fn render(number: u32) -> [String; 5] {
    let text = number.to_string();
    let mut rows: [String; 5] = std::array::from_fn(|_| String::new());
    for (digit_index, ch) in text.chars().enumerate() {
        let Some(digit) = ch.to_digit(10) else {
            continue;
        };
        for (row, out) in rows.iter_mut().enumerate() {
            if digit_index > 0 {
                out.push(' ');
            }
            out.push_str(DIGITS[digit as usize][row]);
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_digit_renders_five_rows_of_equal_width() {
        for (digit, rows) in DIGITS.iter().enumerate() {
            assert_eq!(rows.len(), 5, "digit {digit}");
            let width = rows[0].chars().count();
            assert!(width > 0);
            for row in rows {
                assert_eq!(row.chars().count(), width, "digit {digit}: {row:?}");
            }
        }
        let rendered = render(24);
        assert_eq!(rendered.len(), 5);
        assert!(rendered.iter().all(|row| row.chars().count() == 7));
    }
}
