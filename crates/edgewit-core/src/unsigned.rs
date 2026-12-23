//! `unsigned_long`: whole numbers from 0 to 2^64 - 1, read as Java's `BigDecimal` reads them (ADR 0178).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/unsigned-long/>

use serde_json::Value;

/// The most digits a value below 2^64 has.
const DIGITS: usize = 20;

/// A number that fits: its whole part, and whether it has a fraction besides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsigned {
    pub whole: u64,
    pub fraction: bool,
}

/// Why a value is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NoNumber,
    OutOfRange,
}

/// `text` as an `unsigned_long`: a sign, digits, a fraction and an exponent, without spaces around them.
///
/// # Errors
///
/// A text that is no number, or one of a number below 0 or above 2^64 - 1.
pub fn read(text: &str) -> Result<Unsigned, Refusal> {
    let (negative, unsigned) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => {
            let exponent = exponent.parse::<i32>().map_err(|_| Refusal::NoNumber)?;
            (mantissa, i64::from(exponent))
        }
        None => (unsigned, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = [whole, fraction].concat();
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Refusal::NoNumber);
    }
    let significant = digits.trim_start_matches('0');
    if significant.is_empty() {
        return Ok(Unsigned {
            whole: 0,
            fraction: false,
        });
    }
    if negative {
        return Err(Refusal::OutOfRange);
    }
    // How many of the significant digits are before the point, once the exponent has moved it.
    let zeros = i64::try_from(digits.len() - significant.len()).unwrap_or(i64::MAX);
    let point = i64::try_from(whole.len()).unwrap_or(i64::MAX) + exponent - zeros;
    let point = usize::try_from(point).unwrap_or(0);
    if point > DIGITS {
        return Err(Refusal::OutOfRange);
    }
    let (before, after) = significant.split_at(point.min(significant.len()));
    let whole = if point == 0 {
        0
    } else {
        let padded = format!("{before:0<point$}");
        padded.parse().map_err(|_| Refusal::OutOfRange)?
    };
    Ok(Unsigned {
        whole,
        fraction: after.bytes().any(|digit| digit != b'0'),
    })
}

/// A JSON number or string as an `unsigned_long`.
///
/// # Errors
///
/// Those of [`read`]; any other JSON value is no number.
pub fn of(value: &Value) -> Result<Unsigned, Refusal> {
    match value {
        Value::Number(number) => read(&number.to_string()),
        Value::String(text) => read(text),
        _ => Err(Refusal::NoNumber),
    }
}

/// A document's `value` without its fraction, so that -0.5 is 0; `None` when it does not fit.
#[must_use]
pub fn cut(value: &Value) -> Option<u64> {
    let text = match value {
        Value::Number(number) => &number.to_string(),
        Value::String(text) => text,
        _ => return None,
    };
    let (positive, most) = match text.strip_prefix('-') {
        Some(rest) if !rest.starts_with('+') => (rest, 0),
        _ => (text.as_str(), u64::MAX),
    };
    let whole = read(positive).ok()?.whole;
    (whole <= most).then_some(whole)
}

/// OpenSearch's words for a `value` that is no `unsigned_long`.
#[must_use]
pub fn reason(value: &str, refusal: Refusal) -> String {
    match refusal {
        Refusal::NoNumber => format!("For input string: \"{value}\""),
        Refusal::OutOfRange => format!("Value [{value}] is out of range for an unsigned long"),
    }
}

#[cfg(test)]
mod tests;
