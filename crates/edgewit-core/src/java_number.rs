//! Numbers in strings as Java's `Long.parseLong` and `Double.parseDouble` read them: OpenSearch coerces a string in a
//! numeric field and detects numbers (`numeric_detection`) with them. A long is an optional sign and ASCII digits; a
//! double may also have surrounding whitespace, a fraction, an exponent, a `d` or `f` suffix, or be `NaN` or
//! `Infinity`. Hexadecimal doubles (`0x1p3`) are not read.
//! <https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/lang/Double.html#valueOf(java.lang.String)>

use std::borrow::Cow;

use crate::error::IndexError;

/// `text` as `Long.parseLong` reads it.
#[must_use]
pub fn parse_long(text: &str) -> Option<i64> {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// `text` as `Integer.decode` reads it: a number of base 16 after `0x` or `#`, and of base 8 after another `0`.
#[must_use]
pub fn decode(text: &str) -> Option<i32> {
    let (sign, rest) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.strip_prefix('+').unwrap_or(text)),
    };
    let after = |starts: [&str; 3]| {
        starts
            .into_iter()
            .find_map(|start| rest.strip_prefix(start))
    };
    let (digits, base) = match after(["0x", "0X", "#"]) {
        Some(digits) => (digits, 16),
        None => match rest.strip_prefix('0').filter(|digits| !digits.is_empty()) {
            Some(digits) => (digits, 8),
            None => (rest, 10),
        },
    };
    let is_bare = digits.starts_with(|first: char| first.is_ascii_hexdigit());
    is_bare
        .then(|| i32::from_str_radix(&format!("{sign}{digits}"), base).ok())
        .flatten()
}

/// `text` as `Double.parseDouble` reads it; `NaN` and the infinities included.
#[must_use]
pub fn parse_double(text: &str) -> Option<f64> {
    decimal(text)?.parse().ok()
}

/// `text` as `Float.parseFloat` reads it.
#[must_use]
pub fn parse_float(text: &str) -> Option<f32> {
    decimal(text)?.parse().ok()
}

/// Whether `BigDecimal` reads `text`, with which OpenSearch reads what `Long.parseLong` does not: a decimal number without
/// blanks around it or a letter for its type.
#[must_use]
pub fn is_decimal(text: &str) -> bool {
    let is_bare = !text.starts_with(|ch: char| ch <= ' ')
        && text.ends_with(['.', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9']);
    is_bare && parse_double(text).is_some()
}

/// OpenSearch's words for a `text` that is no number.
#[must_use]
pub fn not_a_number(text: &str) -> String {
    format!("For input string: \"{text}\"")
}

/// The error of `Double.parseDouble` for a `text` that it does not read.
#[must_use]
pub fn refusal(text: &str) -> IndexError {
    let trimmed = text.trim_matches(|ch: char| ch <= ' ');
    let digits = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
    let digits = digits.trim_start_matches(|ch: char| ch.is_ascii_digit());
    let fraction = digits.strip_prefix('.');
    let rest = fraction.map(|rest| rest.trim_start_matches(|ch: char| ch.is_ascii_digit()));
    let mut error = IndexError::number_format(text);
    if rest.is_some_and(|rest| rest.starts_with('.')) {
        "multiple points".clone_into(&mut error.reason);
    } else if trimmed.is_empty() {
        "empty String".clone_into(&mut error.reason);
    }
    error
}

/// `text` in the form Rust's parser reads, when Java reads it as a double.
fn decimal(text: &str) -> Option<Cow<'_, str>> {
    let text = text.trim_matches(|ch: char| ch <= ' ');
    let (sign, body) = match text.as_bytes().first()? {
        b'+' | b'-' => text.split_at(1),
        _ => ("", text),
    };
    match body {
        "NaN" => return Some(Cow::Borrowed("NaN")),
        "Infinity" => return Some(Cow::Owned(format!("{sign}inf"))),
        _ => {}
    }
    let body = body.strip_suffix(['d', 'D', 'f', 'F']).unwrap_or(body);
    let (mantissa, exponent) = match body.find(['e', 'E']) {
        Some(at) => (&body[..at], Some(&body[at + 1..])),
        None => (body, None),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if whole.len() + fraction.len() == 0 || !digits(whole) || !digits(fraction) {
        return None;
    }
    if let Some(exponent) = exponent {
        let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        if exponent.is_empty() || !digits(exponent) {
            return None;
        }
    }
    Some(Cow::Owned(format!("{sign}{body}")))
}

#[cfg(test)]
mod tests;
