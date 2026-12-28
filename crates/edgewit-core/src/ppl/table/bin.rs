//! `bin` (ADR 0414): the range that a number is in, as a text, and the start of the step that a time is in.

use serde_json::Value;

use super::{Table, beside::reader};
use crate::{
    aggs::render::java_double,
    java_number::parse_double,
    mapping::FieldType,
    ppl::{
        command::{Bin, Width},
        illegal, refused,
    },
    sql::{SqlError, kind::Kind, rows::first},
};
use time::Steps;

mod time;

/// How the numbers of a column are put into ranges.
#[derive(Debug, Clone, Copy)]
enum Ranges {
    /// Of no width: nothing is in one.
    None,
    /// As wide as this, from 0, and written with as many digits as the width asks for.
    Wide(f64),
    /// As wide as this, written as Java writes a double.
    Plain(f64),
    /// `2log10`: from a power of the base, times the factor, to the next.
    Powers { factor: f64, base: f64 },
}

fn power(exponent: f64) -> f64 {
    10_f64.powf(exponent)
}

/// The number that `value` is, or that its text writes.
fn number(value: &Value) -> Option<f64> {
    match first(value) {
        Value::String(text) => parse_double(text.trim()),
        value => value.as_f64(),
    }
}

impl Ranges {
    /// Those that `width` asks for, of numbers from `least` to `greatest`.
    fn new(width: &Width, ends: Option<(f64, f64)>) -> Result<Self, SqlError> {
        if let Width::Span(text) = width {
            return Self::spanned(text);
        }
        let Some((least, greatest)) = ends.filter(|(least, greatest)| greatest > least) else {
            return Ok(Self::None);
        };
        let range = greatest - least;
        let magnitude = power(range.log10().floor());
        Ok(match *width {
            Width::Least(least) if least <= 0.0 => Self::None,
            Width::Least(least) if magnitude >= least => Self::Wide(magnitude),
            Width::Least(least) => Self::Wide(power(least.log10().ceil())),
            Width::Count(count) => Self::Wide(at_most(f64::from(count), range, greatest)),
            Width::Ends(Some(start), Some(end)) => {
                let range = greatest.max(end) - least.min(start);
                let exponent = range.log10();
                let floor = exponent.floor();
                let is_power = (exponent - floor).abs() < 1e-10;
                Self::Wide(power(if is_power { floor - 1.0 } else { floor }))
            }
            Width::Ends(..) => Self::None,
            _ => Self::Plain(magnitude.floor()),
        })
    }

    /// Those as wide as `text` writes; a unit of time after a number says nothing here.
    fn spanned(text: &str) -> Result<Self, SqlError> {
        let text = text.to_ascii_lowercase();
        if text == "ln" {
            return Ok(Self::Powers {
                factor: 1.0,
                base: std::f64::consts::E,
            });
        }
        let Some((factor, base)) = text.split_once("log") else {
            let digits = text.trim_end_matches(char::is_alphabetic);
            return Ok(parse_double(digits).map_or(Self::None, Self::Wide));
        };
        let factor = if factor.is_empty() {
            1.0
        } else {
            parse_double(factor).unwrap_or_default()
        };
        let base = if base == "e" {
            std::f64::consts::E
        } else {
            parse_double(base).unwrap_or_default()
        };
        if base <= 1.0 {
            let base = java_double(base);
            return Err(illegal(format!("Log base must be > 1.0, got: {base}")));
        }
        if factor <= 0.0 {
            return Err(illegal(format!(
                "Log coefficient must be > 0.0, got coefficient={}, base={}",
                java_double(factor),
                java_double(base)
            )));
        }
        Ok(Self::Powers { factor, base })
    }

    /// The range that `value` is in, as `10-20`.
    fn of(self, value: Option<f64>) -> Value {
        let (Self::Wide(width) | Self::Plain(width)) = self else {
            let Self::Powers { factor, base } = self else {
                return Value::Null;
            };
            let Some(value) = value.filter(|value| *value > 0.0) else {
                return "Invalid".into();
            };
            let step = ((value / factor).ln() / base.ln()).floor();
            let end = |step: f64| java_double(factor * base.powf(step));
            return format!("{}-{}", end(step), end(step + 1.0)).into();
        };
        let Some(value) = value.filter(|_| width > 0.0) else {
            return Value::Null;
        };
        let start = (value / width).floor() * width;
        let end = start + width;
        if matches!(self, Self::Plain(_)) {
            // As SQL writes a double.
            let text = |end: f64| {
                if end == 0.0 {
                    "0E0".to_owned()
                } else {
                    java_double(end)
                }
            };
            return format!("{}-{}", text(start), text(end)).into();
        }
        let digits = match width {
            _ if width.fract() == 0.0 => 0,
            _ if width >= 1.0 => 1,
            _ if width >= 0.1 => 2,
            _ if width >= 0.01 => 3,
            _ => 4,
        };
        format!("{}-{}", rounded(start, digits), rounded(end, digits)).into()
    }
}

/// The least power of ten of which no more than `count` ranges hold a `range` up to `greatest`.
fn at_most(count: f64, range: f64, greatest: f64) -> f64 {
    let exponent = (range / count).log10().ceil();
    let width = power(exponent);
    let mut needed = (range / width).ceil();
    if greatest % width == 0.0 {
        needed += 1.0;
    }
    if needed > count {
        power(exponent + 1.0)
    } else {
        width
    }
}

/// `number` with so many `digits` after its point, as Java's `%.2f` has it: the shortest text that is the number, with a
/// half rounded away from zero.
fn rounded(number: f64, digits: usize) -> String {
    let text = number.to_string();
    let places = text.split_once('.').map_or(0, |(_, places)| places.len());
    if places > digits && text.as_bytes()[text.len() - places + digits] == b'5' {
        // More than a half, however little: what is after it does not matter.
        let more = format!("{text}9");
        return format!("{:.digits$}", more.parse().unwrap_or(number));
    }
    format!("{number:.digits$}")
}

impl Table {
    /// The field with the range or the step of each value in its place, or beside it under a name of its own.
    pub(super) fn bin(mut self, bin: &Bin) -> Result<Self, SqlError> {
        let kind = self.field(&bin.field)?.kind;
        let is_time = matches!(kind.core(), "TIMESTAMP" | "DATE");
        let is_number = kind.rank().is_some() || kind.core() == "UNSIGNED_LONG";
        let (shown, values) = if is_time {
            let steps = Steps::new(&bin.width, bin.align.as_deref())?;
            let read = |row| steps.of(&kind, reader(row)(&bin.field));
            (steps.kind(), self.rows.iter().map(read).collect::<Vec<_>>())
        } else if is_number || kind.is_string() {
            let read = |row| number(&reader(row)(&bin.field));
            let numbers: Vec<Option<f64>> = self.rows.iter().map(read).collect();
            let ends = numbers.iter().flatten().fold(None, |ends, number| {
                let (least, greatest) = ends.unwrap_or((*number, *number));
                Some((number.min(least), number.max(greatest)))
            });
            let ranges = Ranges::new(&bin.width, ends)?;
            let ranges = numbers.into_iter().map(|number| ranges.of(number));
            (Kind::from(FieldType::Keyword), ranges.collect())
        } else {
            return Err(refused(
                "SemanticCheckException",
                format!(
                    "Cannot apply binning to field '{}': unsupported type",
                    bin.field
                ),
            ));
        };
        for (row, value) in self.rows.iter_mut().zip(values) {
            row.insert(bin.name.clone(), value);
        }
        self.set(&bin.name, shown);
        Ok(self)
    }
}

#[cfg(test)]
mod tests;
