//! Java's `DecimalFormat`, which an aggregation's numeric `format` is: `#,##0.00`, `0.0%`, `0.##E0`.
//! <https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/text/DecimalFormat.html>

use super::values::{to_f64, to_i64};
use crate::error::IndexError;

/// A parsed pattern.
#[derive(Debug, Clone, PartialEq)]
pub struct Decimal {
    prefix: String,
    suffix: String,
    /// The prefix and suffix of a negative number, when the pattern gives them after a `;`.
    negative: Option<(String, String)>,
    multiplier: f64,
    /// The fewest digits before the decimal point.
    whole: usize,
    /// How many `#` stand before those.
    optional: usize,
    /// The fewest and the most digits after it.
    fraction: (usize, usize),
    /// Whether the decimal point shows without a digit after it.
    point: bool,
    /// How many digits a `,` parts, 0 for none.
    group: usize,
    /// The fewest digits of the exponent of scientific notation.
    exponent: Option<usize>,
}

/// The digits of a pattern: `#` before the first `0`, `0`, and `#` after it.
#[derive(Default)]
struct Digits {
    left: usize,
    zero: usize,
    right: usize,
    point: Option<usize>,
    group: Option<usize>,
    exponent: Option<usize>,
}

impl Decimal {
    /// Reads `pattern`.
    ///
    /// # Errors
    ///
    /// Java's `illegal_argument_exception` for a malformed one.
    pub fn parse(pattern: &str) -> Result<Self, IndexError> {
        if pattern.is_empty() {
            return Ok(Self::every_digit());
        }
        let malformed = |what: &str| IndexError::illegal_argument(format!("{what} \"{pattern}\""));
        let mut parts = Affixes::split(pattern).ok_or_else(|| malformed("Malformed pattern"))?;
        let (prefix, digits, suffix) = parts.next(pattern)?;
        let negative = parts.next(pattern)?;
        let mut digits = Digits::read(&digits, &malformed)?;
        let shown = |affix: &str| affix.contains('%') || affix.contains('‰');
        let multiplier = match (shown(&prefix) || shown(&suffix), &prefix, &suffix) {
            (true, prefix, suffix) if prefix.contains('‰') || suffix.contains('‰') => 1000.0,
            (true, _, _) => 100.0,
            _ => 1.0,
        };
        if let (0, Some(point)) = (digits.zero, digits.point)
            && digits.left > 0
        {
            // `#.##` always has a digit before its point, as `0.##` does.
            let whole = point.max(1);
            digits.right = digits.left - whole;
            digits.left = whole - 1;
            digits.zero = 1;
        }
        let total = digits.left + digits.zero + digits.right;
        let point = digits.point.unwrap_or(total);
        Ok(Self {
            whole: point.saturating_sub(digits.left),
            optional: digits.left,
            fraction: (
                (digits.left + digits.zero).saturating_sub(point),
                total - point,
            ),
            point: digits.point == Some(total),
            group: digits.group.unwrap_or(0),
            exponent: digits.exponent,
            negative: (!negative.1.is_empty()).then_some((negative.0, negative.2)),
            prefix,
            suffix,
            multiplier,
        })
    }

    /// What Java makes of an empty pattern: the shortest digits that tell the number apart, in groups of three.
    fn every_digit() -> Self {
        Self {
            prefix: String::new(),
            suffix: String::new(),
            negative: None,
            multiplier: 1.0,
            whole: 0,
            optional: 0,
            fraction: (0, usize::MAX),
            point: false,
            group: 3,
            exponent: None,
        }
    }

    /// `value` as the pattern shows it.
    #[must_use]
    pub fn show(&self, value: f64) -> String {
        if value.is_nan() {
            return "NaN".to_owned();
        }
        let magnitude = value.abs() * self.multiplier;
        let digits = if magnitude.is_infinite() {
            "∞".to_owned()
        } else {
            self.digits(magnitude)
        };
        self.signed(value.is_sign_negative(), &digits)
    }

    /// `digits` between the prefix and the suffix that a number of the sign has.
    fn signed(&self, is_negative: bool, digits: &str) -> String {
        match (is_negative, &self.negative) {
            (true, Some((prefix, suffix))) => format!("{prefix}{digits}{suffix}"),
            (true, None) => format!("-{}{digits}{}", self.prefix, self.suffix),
            _ => format!("{}{digits}{}", self.prefix, self.suffix),
        }
    }

    /// As [`Self::show`], with every digit of a number that an `f64` does not hold.
    #[must_use]
    pub fn show_whole(&self, value: i64) -> String {
        if self.exponent.is_some() {
            return self.show(to_f64(value));
        }
        let times = u128::from(to_i64(self.multiplier).unsigned_abs());
        let digits = self.laid_out(&(u128::from(value.unsigned_abs()) * times).to_string());
        self.signed(value < 0, &digits)
    }

    fn digits(&self, magnitude: f64) -> String {
        match self.exponent {
            Some(least) => self.scientific(magnitude, least),
            None => self.plain(magnitude),
        }
    }

    /// `magnitude` with an exponent of at least `least` digits, step for step as Java's `subformat` writes it: with more
    /// `#` than `0` before the point, the exponent is a multiple of their number.
    fn scientific(&self, magnitude: f64, least: usize) -> String {
        let most = self.optional + self.whole;
        let precision = (most + self.fraction.1).saturating_sub(1);
        // Java rounds a double that a `long` holds as one, a tie up, and any other half to even.
        let is_long = magnitude.fract() == 0.0 && magnitude < to_f64(i64::MAX);
        let text = match is_long.then(|| rounded_up(to_i64(magnitude), precision)) {
            Some(whole) => format!("{whole:.precision$e}"),
            None => format!("{magnitude:.precision$e}"),
        };
        let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
        let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
        let digits = digits.trim_end_matches('0');
        // Where the point stands in `digits`.
        let at = match digits {
            "" => 0,
            _ => exponent.parse::<i64>().unwrap_or(0) + 1,
        };
        let count = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
        let is_multiple = most > 1 && self.optional > 0;
        let exponent = if is_multiple {
            (at - 1).div_euclid(count(most)) * count(most)
        } else {
            at - count(self.whole)
        };
        let whole = match (digits, is_multiple) {
            ("", true) => 1,
            ("", false) => self.whole,
            _ => usize::try_from(at - exponent).unwrap_or(0),
        };
        let shown = digits.len().max(self.whole + self.fraction.0).max(whole);
        let mut out = format!("{digits:0<shown$}");
        if self.point || shown > whole {
            out.insert(whole, '.');
        }
        let exponent = if digits.is_empty() { 0 } else { exponent };
        let sign = if exponent < 0 { "-" } else { "" };
        format!("{out}E{sign}{:0least$}", exponent.unsigned_abs())
    }

    /// `magnitude` without an exponent. Both Java and Rust round the double's exact value, half to even.
    fn plain(&self, magnitude: f64) -> String {
        let text = match self.fraction.1 {
            most if most < usize::MAX && magnitude.fract() != 0.0 => format!("{magnitude:.most$}"),
            _ if (EVERY..LONG).contains(&magnitude) => long(magnitude),
            // Java writes zeros past the digits that tell a number from the next one, as `to_string` does.
            _ => magnitude.to_string(),
        };
        self.laid_out(&text)
    }

    /// The digits of `text`, a number with all the digits after its point that may show, in the groups of the pattern.
    fn laid_out(&self, text: &str) -> String {
        let least = self.fraction.0;
        let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
        let mut fraction = format!("{fraction:0<least$}");
        while fraction.len() > least && fraction.ends_with('0') {
            fraction.pop();
        }
        let whole = whole.trim_start_matches('0');
        let mut whole = format!("{whole:0>width$}", width = self.whole);
        if whole.is_empty() && fraction.is_empty() {
            whole.push('0');
        }
        let mut out = String::new();
        for (at, digit) in whole.chars().enumerate() {
            if self.group > 0 && at > 0 && (whole.len() - at).is_multiple_of(self.group) {
                out.push(',');
            }
            out.push(digit);
        }
        if self.point || !fraction.is_empty() {
            out.push('.');
            out.push_str(&fraction);
        }
        out
    }
}

/// Two to the 53rd: from here on, an `f64` has no longer every whole number.
const EVERY: f64 = 9_007_199_254_740_992.0;

/// Two to the 63rd, the end of Java's `long`.
const LONG: f64 = 9_223_372_036_854_775_808.0;

/// The digits that Java writes for a `magnitude` from [`EVERY`] to [`LONG`]: all but the last one or two, which are
/// zeros where a step between two numbers is wide enough.
fn long(magnitude: f64) -> String {
    let n = to_i64(magnitude);
    let lost = match n.ilog2() {
        ..=57 => 1,
        58..=60 => 10,
        _ => 100,
    };
    let up = i64::from(lost > 1 && n % lost >= lost / 2);
    ((n / lost + up) * lost).to_string()
}

/// `n`, not negative, with zeros after its first digit and `precision` more, a tie rounded up.
fn rounded_up(n: i64, precision: usize) -> i64 {
    let extra = n.to_string().len().saturating_sub(precision + 1);
    let step = 10_i64.pow(u32::try_from(extra).unwrap_or(0));
    let up = i64::from(n % step >= step - step / 2 && step > 1);
    (n / step + up).saturating_mul(step)
}

impl Digits {
    fn read(text: &str, malformed: &dyn Fn(&str) -> IndexError) -> Result<Self, IndexError> {
        let mut digits = Self::default();
        let mut rest = text.chars();
        while let Some(c) = rest.next() {
            match c {
                '#' if digits.zero > 0 => digits.right += 1,
                '#' => digits.left += 1,
                '0' if digits.right > 0 => {
                    return Err(malformed("Unexpected '0' in pattern"));
                }
                '0' => digits.zero += 1,
                ',' => {
                    digits.group = Some(0);
                    continue;
                }
                '.' if digits.point.is_some() => {
                    return Err(malformed("Multiple decimal separators in pattern"));
                }
                '.' => {
                    digits.point = Some(digits.left + digits.zero + digits.right);
                    continue;
                }
                _ => {
                    let least = rest.as_str();
                    if least.is_empty() || least.contains(|c| c != '0') {
                        return Err(malformed("Malformed exponential pattern"));
                    }
                    digits.exponent = Some(least.len());
                    break;
                }
            }
            if let (Some(group), None) = (&mut digits.group, digits.point) {
                *group += 1;
            }
        }
        if digits.group == Some(0) {
            return Err(malformed("Malformed pattern"));
        }
        Ok(digits)
    }
}

/// A pattern's characters, each with whether it was quoted.
struct Affixes {
    chars: std::iter::Peekable<std::vec::IntoIter<(char, bool)>>,
}

impl Affixes {
    /// `None` when a quote stays open.
    fn split(pattern: &str) -> Option<Self> {
        let mut chars = Vec::new();
        let mut quoted = false;
        let mut rest = pattern.chars().peekable();
        while let Some(c) = rest.next() {
            if c != '\'' {
                chars.push((c, quoted));
            } else if rest.peek() == Some(&'\'') {
                rest.next();
                chars.push(('\'', true));
            } else {
                quoted = !quoted;
            }
        }
        (!quoted).then(|| Self {
            chars: chars.into_iter().peekable(),
        })
    }

    /// The prefix, the digits and the suffix up to the next `;`.
    fn next(&mut self, pattern: &str) -> Result<(String, String, String), IndexError> {
        let is_digit = |c: char| matches!(c, '#' | '0' | ',' | '.');
        let mut parts = (String::new(), String::new(), String::new());
        while let Some((c, quoted)) = self.chars.next() {
            if quoted {
                let affix = if parts.1.is_empty() {
                    &mut parts.0
                } else {
                    &mut parts.2
                };
                affix.push(c);
            } else if c == ';' {
                break;
            } else if parts.1.is_empty() && !is_digit(c) {
                parts.0.push(c);
            } else if parts.2.is_empty() && is_digit(c) {
                parts.1.push(c);
            } else if parts.2.is_empty() && c == 'E' {
                parts.1.push(c);
                while let Some((zero, _)) = self.chars.next_if(|(c, _)| *c == '0') {
                    parts.1.push(zero);
                }
            } else if is_digit(c) {
                return Err(IndexError::illegal_argument(format!(
                    "Unquoted special character '{c}' in pattern \"{pattern}\""
                )));
            } else {
                parts.2.push(c);
            }
        }
        Ok(parts)
    }
}

mod read;
#[cfg(test)]
mod tests;
