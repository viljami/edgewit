//! What `tostring(n, format)` writes, from the digits of the number, so that none is lost.

use crate::java_number;

/// A decimal number by its digits.
struct Decimal {
    is_negative: bool,
    /// The digits before the point, without leading zeros.
    whole: String,
    fraction: String,
}

/// How many digits an exponent may add.
const LONGEST: i64 = 1000;

/// The number `text`, as Java writes one, in `format`: `hex`, `binary`, `commas`, `duration` or `duration_millis`; as it is in
/// any other. `None` for a text that is no number.
pub fn shown(text: &str, format: &str) -> Option<String> {
    if !java_number::is_decimal(text) {
        return None;
    }
    let number = Decimal::read(text)?;
    Some(match format {
        "hex" => number.signed(&format!("{:x}", number.magnitude()?)),
        "binary" => number.signed(&format!("{:b}", number.magnitude()?)),
        "commas" => number.with_commas(),
        "duration" => clock(number.low_bits()?.wrapping_mul(1000)),
        "duration_millis" => clock(number.low_bits()?),
        _ => plain(text)?,
    })
}

impl Decimal {
    fn read(text: &str) -> Option<Self> {
        let is_negative = text.starts_with('-');
        let text = text.strip_prefix(['+', '-']).unwrap_or(text);
        let (digits, exponent) = match text.split_once(['e', 'E']) {
            Some((digits, exponent)) => (digits, exponent.parse::<i64>().ok()?),
            None => (text, 0),
        };
        if exponent.abs() > LONGEST {
            return None;
        }
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        let shift = usize::try_from(exponent.unsigned_abs()).ok()?;
        let zeros = "0".repeat(shift);
        let (whole, fraction) = if exponent < 0 {
            let all = format!("{zeros}{whole}");
            let (whole, moved) = all.split_at(all.len() - shift);
            (whole.to_owned(), format!("{moved}{fraction}"))
        } else {
            let zeros = zeros.get(fraction.len()..).unwrap_or_default();
            let all = format!("{fraction}{zeros}");
            let (moved, fraction) = all.split_at(shift);
            (format!("{whole}{moved}"), fraction.to_owned())
        };
        Some(Self {
            is_negative,
            whole: whole.trim_start_matches('0').to_owned(),
            fraction,
        })
    }

    /// The whole part without its sign, `None` past 128 bits.
    fn magnitude(&self) -> Option<u128> {
        if self.whole.is_empty() {
            return Some(0);
        }
        self.whole.parse().ok()
    }

    /// `digits` of the whole part with its sign.
    fn signed(&self, digits: &str) -> String {
        let sign = if self.is_negative && !self.whole.is_empty() {
            "-"
        } else {
            ""
        };
        format!("{sign}{digits}")
    }

    /// The low 32 bits of the whole part, as Java's `intValue`.
    fn low_bits(&self) -> Option<i32> {
        let magnitude: u32 = num_traits::AsPrimitive::as_(self.magnitude()?);
        let low = magnitude.cast_signed();
        Some(if self.is_negative {
            low.wrapping_neg()
        } else {
            low
        })
    }

    /// The number with a comma between each three digits, and at most two after the point: a half goes to the even one.
    fn with_commas(&self) -> String {
        let shown = self.fraction.get(..2).unwrap_or(&self.fraction);
        let rest = self.fraction.get(2..).unwrap_or_default();
        let mut digits: Vec<u8> = self
            .whole
            .bytes()
            .chain(format!("{shown:0<2}").bytes())
            .collect();
        let last_is_odd = digits.last().is_some_and(|digit| digit % 2 == 1);
        let is_half = rest.starts_with('5') && rest[1..].bytes().all(|digit| digit == b'0');
        let goes_up = rest.starts_with(['5', '6', '7', '8', '9']) && (!is_half || last_is_odd);
        if goes_up {
            let nines = digits
                .iter()
                .rev()
                .take_while(|digit| **digit == b'9')
                .count();
            let end = digits.len();
            digits[end - nines..].fill(b'0');
            match digits[..end - nines].last_mut() {
                Some(digit) => *digit += 1,
                None => digits.insert(0, b'1'),
            }
        }
        let digits: Vec<char> = digits.into_iter().map(char::from).collect();
        let (whole, cents) = digits.split_at(digits.len() - 2);
        let mut out = String::from(if self.is_negative { "-" } else { "" });
        for (at, digit) in whole.iter().enumerate() {
            if at > 0 && (whole.len() - at).is_multiple_of(3) {
                out.push(',');
            }
            out.push(*digit);
        }
        if whole.is_empty() {
            out.push('0');
        }
        let cents: String = cents.iter().collect();
        let cents = cents.trim_end_matches('0');
        if !cents.is_empty() {
            out.push('.');
            out.push_str(cents);
        }
        out
    }
}

/// `text` as Java's `BigDecimal` writes it: with an exponent where zeros would be added after the digits or more than five
/// before them.
fn plain(text: &str) -> Option<String> {
    let number = Decimal::read(text)?;
    let (digits, exponent) = match text.split_once(['e', 'E']) {
        Some((digits, exponent)) => (digits, exponent.parse::<i64>().ok()?),
        None => (text, 0),
    };
    let digits = digits.strip_prefix(['+', '-']).unwrap_or(digits);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let all = format!("{whole}{fraction}");
    let kept = match all.trim_start_matches('0') {
        "" => "0",
        kept => kept,
    };
    let is_zero = kept == "0";
    let sign = if number.is_negative && !is_zero {
        "-"
    } else {
        ""
    };
    let scale = i64::try_from(fraction.len()).ok()? - exponent;
    let power = i64::try_from(kept.len()).ok()? - 1 - scale;
    if scale < 0 || power < -6 {
        let (first, rest) = kept.split_at(1);
        let point = if rest.is_empty() { "" } else { "." };
        return Some(format!("{sign}{first}{point}{rest}E{power:+}"));
    }
    let whole = if number.whole.is_empty() {
        "0"
    } else {
        &number.whole
    };
    let point = if number.fraction.is_empty() { "" } else { "." };
    Some(format!("{sign}{whole}{point}{}", number.fraction))
}

/// The time of day `millis` after midnight, UTC: `23:59:59`.
fn clock(millis: i32) -> String {
    let seconds = millis.div_euclid(1000).rem_euclid(86_400);
    let (minutes, seconds) = (seconds / 60, seconds % 60);
    format!("{:02}:{:02}:{seconds:02}", minutes / 60, minutes % 60)
}

#[cfg(test)]
mod tests;
