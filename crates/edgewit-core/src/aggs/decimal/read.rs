//! Reading a number written in a pattern, as Java's `DecimalFormat.parse` does.

use super::Decimal;

impl Decimal {
    /// The number `text` starts with, written as the pattern shows it; `None` when it starts with none.
    #[must_use]
    pub fn read(&self, text: &str) -> Option<f64> {
        let (negative, negative_suffix) = match &self.negative {
            Some((prefix, suffix)) => (prefix.clone(), suffix),
            None => (format!("-{}", self.prefix), &self.suffix),
        };
        let (rest, suffix, sign) = match text.strip_prefix(&negative) {
            Some(rest) if negative.len() > self.prefix.len() => (rest, negative_suffix, -1.0),
            _ => (text.strip_prefix(&self.prefix)?, &self.suffix, 1.0),
        };
        let (number, rest) = self.number(rest)?;
        rest.starts_with(suffix.as_str())
            .then(|| sign * number / self.multiplier)
    }

    /// The digits `text` starts with, with groups, a decimal point and an exponent, and what follows them.
    fn number<'t>(&self, text: &'t str) -> Option<(f64, &'t str)> {
        let mut digits = String::new();
        let mut rest = text;
        for c in text.chars() {
            match c {
                '0'..='9' => digits.push(c),
                '.' if !digits.contains('.') => digits.push(c),
                ',' if self.group > 0 && !digits.contains('.') => {}
                _ => break,
            }
            rest = &rest[c.len_utf8()..];
        }
        if !digits.contains(|c: char| c.is_ascii_digit()) {
            return None;
        }
        if let Some(after) = rest.strip_prefix('E') {
            let unsigned = after.strip_prefix('-').unwrap_or(after);
            let length = unsigned.len()
                - unsigned
                    .trim_start_matches(|c: char| c.is_ascii_digit())
                    .len();
            if length > 0 {
                let end = after.len() - unsigned.len() + length;
                digits.push('e');
                digits.push_str(&after[..end]);
                rest = &after[end..];
            }
        }
        Some((digits.parse().ok()?, rest))
    }
}
