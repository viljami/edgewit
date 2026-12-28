//! The steps of a time (ADR 0414), which are narrower than those of `span`: no weeks, quarters or years, and months as
//! `2024-01`.

use serde_json::Value;

use crate::{
    mapping::FieldType,
    ppl::{command::Width, illegal, refused},
    sql::{
        SqlError,
        expression::{Instant, Step, Unit},
        kind::Kind,
    },
};

/// The first second of a day in July 2025, from which `aligntime='@d'` counts in OpenSearch too.
const DAY: i64 = 1_753_660_800;

const SECOND: i64 = 1_000_000;

/// How the times of a column are put into steps.
#[derive(Debug, Clone, Copy)]
pub enum Steps {
    /// So many microseconds, counted from a time that is so many after 1970.
    Micros {
        size: i64,
        from: i64,
    },
    Days(i64),
    Months(i64),
}

/// Java's error for a `text` that is no number.
fn unread(text: &str) -> SqlError {
    refused(
        "NumberFormatException",
        format!("For input string: \"{text}\""),
    )
}

impl Steps {
    pub fn new(width: &Width, align: Option<&str>) -> Result<Self, SqlError> {
        let text = match width {
            Width::Default => "1h",
            Width::Span(text) => text.as_str(),
            Width::Least(_) => {
                return Err(illegal(
                    "Minspan binning is only supported for numeric fields, not time-based fields",
                ));
            }
            Width::Ends(..) => {
                return Err(illegal(
                    "Range binning (start/end) is only supported for numeric fields, not time-based fields",
                ));
            }
            Width::Count(_) => {
                return Err(illegal(
                    "The 'bins' parameter is not supported on a timestamp field in this context.",
                ));
            }
        };
        let digits = text.trim_end_matches(char::is_alphabetic);
        let count: i64 = digits.parse().map_err(|_| unread(text))?;
        // Without a unit, hours.
        let unit = match &text[digits.len()..] {
            "" => "h",
            unit => unit,
        };
        let step = Step::read(&format!("1{unit}")).ok_or_else(|| unread(text))?;
        let each = step.size.as_i64().unwrap_or(1);
        let micros = match step.unit {
            Some(Unit::Microsecond) => each,
            Some(Unit::Second) => SECOND,
            Some(Unit::Minute) => 60 * SECOND,
            Some(Unit::Hour) => 3_600 * SECOND,
            Some(Unit::Day) => return Ok(Self::Days(count)),
            Some(Unit::Month) => return Ok(Self::Months(count)),
            _ => return Err(unread(text)),
        };
        let size = count.saturating_mul(micros);
        if micros < SECOND {
            if size >= SECOND {
                return Err(illegal(format!(
                    "Sub-second span {text} must be less than 1 second"
                )));
            }
            if size > 0 && SECOND % size != 0 {
                return Err(illegal(format!(
                    "1 second must be evenly divisible by span {text}"
                )));
            }
            return Ok(Self::Micros { size, from: 0 });
        }
        let from = align.map(aligned).transpose()?.unwrap_or(0);
        Ok(Self::Micros {
            size,
            from: from.saturating_mul(SECOND),
        })
    }

    /// The type of the starts.
    pub fn kind(self) -> Kind {
        match self {
            Self::Months(_) => FieldType::Keyword.into(),
            _ => Kind::TIMESTAMP,
        }
    }

    /// The start of the step that `value`, of a column of the type `kind`, is in.
    pub fn of(self, kind: &Kind, value: Value) -> Value {
        let Some(at) = Instant::read(kind, value) else {
            return Value::Null;
        };
        // Days and months before 1970 go up to it, as in Java.
        let start = |number: i64, size: i64| Some(number - number.checked_rem(size)?);
        let found = match self {
            Self::Micros { size, from } => at
                .micros()
                .checked_sub(from)
                .and_then(|since| since.checked_div_euclid(size)?.checked_mul(size))
                .and_then(|since| Instant::of_micros(since.checked_add(from)?)),
            Self::Days(size) => start(at.days(), size).and_then(Instant::of_days),
            Self::Months(size) => {
                let months = start(at.months(), size);
                return months.map(month).into();
            }
        };
        found.map_or(Value::Null, Instant::json)
    }
}

/// `2024-01`, so many months after January 1970.
fn month(months: i64) -> String {
    let year = 1970 + months.div_euclid(12);
    format!("{year:04}-{:02}", months.rem_euclid(12) + 1)
}

/// The second that `text` aligns the steps to: one of its own, or one after the start of a day (`@d+3h`). What cannot be read,
/// `earliest` and `latest` align nothing, as in OpenSearch.
fn aligned(text: &str) -> Result<i64, SqlError> {
    if let Ok(second) = text.parse() {
        return Ok(second);
    }
    let Some(offset) = text.strip_prefix("@d") else {
        return Ok(0);
    };
    let (sign, offset) = match offset.split_at_checked(1) {
        Some(("+", offset)) => (1, offset),
        Some(("-", offset)) => (-1, offset),
        _ => return Ok(DAY),
    };
    let offset = offset.trim().to_ascii_lowercase();
    let (digits, seconds) = match offset.strip_suffix(['h', 'm', 's']) {
        Some(digits) if offset.ends_with('m') => (digits, 60),
        Some(digits) if offset.ends_with('s') => (digits, 1),
        Some(digits) => (digits, 3_600),
        None => (offset.as_str(), 3_600),
    };
    let count: i32 = digits.parse().map_err(|_| unread(digits))?;
    Ok(DAY + sign * i64::from(count) * seconds)
}
