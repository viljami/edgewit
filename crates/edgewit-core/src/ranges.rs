//! The values of `integer_range`, `long_range`, `float_range`, `double_range`, `date_range` and `ip_range` fields (ADR
//! 0224): two ends, both in the range, indexed as hexadecimal digits that sort as the ends do.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/range/>

use std::fmt;

use num_traits::AsPrimitive;
use serde_json::{Map, Value};

use crate::{
    aggs::{render::java_double, zone::Zone},
    analysis::params,
    date_math, document,
    error::{ErrorKind, IndexError},
    fields::{self, Indexed},
    ip, java_number,
    mapping::{FieldType, uncoerced},
    search::describe::java_float,
};

/// One end of a range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum End {
    /// A whole number, or the milliseconds of a date.
    Whole(i64),
    Fraction(f64),
    Address(u128),
}

/// The bit of a number's sign.
const SIGN: u64 = 1 << 63;

impl End {
    /// The end that `value`, a value of a field of the type `of`, is.
    #[must_use]
    pub fn of(value: &Indexed) -> Option<Self> {
        Some(match value {
            Indexed::Long(number) | Indexed::Date(number) => Self::Whole(*number),
            Indexed::Double(number) => Self::Fraction(*number),
            Indexed::Keyword(address) => Self::Address(u128::from_str_radix(address, 16).ok()?),
            _ => return None,
        })
    }

    /// The least and the greatest end that a range of `of` can have, which one without `gte` or `lte` has.
    #[must_use]
    pub fn outermost(of: &FieldType) -> [Self; 2] {
        match of {
            FieldType::Integer => [i32::MIN, i32::MAX].map(|end| Self::Whole(end.into())),
            FieldType::Float | FieldType::Double => {
                [f64::NEG_INFINITY, f64::INFINITY].map(Self::Fraction)
            }
            FieldType::Ip => [u128::MIN, u128::MAX].map(Self::Address),
            _ => [i64::MIN, i64::MAX].map(Self::Whole),
        }
    }

    /// The next value of `of`: the one above, or below. Whole numbers go round, as in OpenSearch, where
    /// `"gt": 2147483647` in an `integer_range` starts at the least number. `None` past the last address.
    #[must_use]
    pub fn next(self, of: &FieldType, above: bool) -> Option<Self> {
        let step = if above { 1 } else { -1 };
        Some(match (self, of) {
            (Self::Whole(number), FieldType::Integer) => {
                let number = i32::try_from(number).ok()?;
                Self::Whole(number.wrapping_add(step).into())
            }
            (Self::Whole(number), _) => Self::Whole(number.wrapping_add(step.into())),
            (Self::Fraction(number), FieldType::Float) => {
                let number: f32 = number.as_();
                let next = if above {
                    number.next_up()
                } else {
                    number.next_down()
                };
                Self::Fraction(next.into())
            }
            (Self::Fraction(number), _) if above => Self::Fraction(number.next_up()),
            (Self::Fraction(number), _) => Self::Fraction(number.next_down()),
            (Self::Address(address), _) if above => Self::Address(address.checked_add(1)?),
            (Self::Address(address), _) => Self::Address(address.checked_sub(1)?),
        })
    }

    /// The end as hexadecimal digits, which sort as the ends do.
    #[must_use]
    pub fn code(self) -> String {
        match self {
            Self::Whole(number) => format!("{:016x}", number.cast_unsigned() ^ SIGN),
            Self::Fraction(number) => {
                let bits = number.to_bits();
                let bits = if bits & SIGN == 0 { bits ^ SIGN } else { !bits };
                format!("{bits:016x}")
            }
            Self::Address(address) => format!("{address:032x}"),
        }
    }

    /// The end of a range of `of` that `code` stands for.
    fn decoded(code: &str, of: &FieldType) -> Option<Self> {
        if let FieldType::Ip = of {
            return Some(Self::Address(u128::from_str_radix(code, 16).ok()?));
        }
        Some(Self::of_bits(u64::from_str_radix(code, 16).ok()?, of))
    }

    /// The end of a range of `of`, other than of addresses, whose code is the number `bits`.
    #[must_use]
    pub fn of_bits(bits: u64, of: &FieldType) -> Self {
        match of {
            FieldType::Float | FieldType::Double if bits & SIGN == 0 => {
                Self::Fraction(f64::from_bits(!bits))
            }
            FieldType::Float | FieldType::Double => Self::Fraction(f64::from_bits(bits ^ SIGN)),
            _ => Self::Whole((bits ^ SIGN).cast_signed()),
        }
    }

    /// The end as Java shows it, one of a range of `of`.
    #[must_use]
    pub fn shown(self, of: &FieldType) -> String {
        match self {
            Self::Whole(number) => number.to_string(),
            Self::Fraction(number) if matches!(of, FieldType::Float) && number.is_finite() => {
                java_float(number.as_())
            }
            Self::Fraction(number) => java_double(number),
            Self::Address(address) => format!("/{}", JavaAddress(address)),
        }
    }
}

/// An address as Java's `InetAddress` shows it, which writes out the zeros of an IPv6 one.
struct JavaAddress(u128);

impl fmt::Display for JavaAddress {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let address = std::net::Ipv6Addr::from(self.0);
        if let Some(address) = address.to_ipv4_mapped() {
            return address.fmt(out);
        }
        let groups = address.segments().map(|group| format!("{group:x}"));
        out.write_str(&groups.join(":"))
    }
}

/// Why a field does not take a value as a range.
#[derive(Debug, Clone, PartialEq)]
pub struct Unfit {
    /// What the error of the document shows as the value.
    pub shown: Value,
    pub why: Box<IndexError>,
    pub skips: Skips,
}

/// What `ignore_malformed` does with a value that is no range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skips {
    /// Leaves it out, and names the field in `_ignored`.
    Named,
    /// Leaves it out without a word.
    Silently,
    /// Refuses the document all the same.
    Not,
}

/// The `value` of a field called `name` whose ranges have ends of the type `of`, as it is indexed. With `coerce`, a number
/// may be a text, and lose its fraction.
///
/// # Errors
///
/// Why the value is no range, as OpenSearch says it.
pub fn read(of: &FieldType, name: &str, value: &Value, coerce: bool) -> Result<String, Unfit> {
    let [low, high] = match (of, value) {
        (_, Value::Object(ends)) => both(of, name, ends, coerce)?,
        (FieldType::Ip, Value::String(text)) => block(text).map_err(|why| Unfit {
            shown: value.clone(),
            why: why.into(),
            skips: Skips::Named,
        })?,
        _ => {
            let why = format!("error parsing field [{name}], expected an object but got {name}");
            return Err(Unfit {
                shown: value.clone(),
                why: IndexError::mapper_parsing(why).into(),
                skips: Skips::Silently,
            });
        }
    };
    let codes = [low, high].map(End::code);
    if codes[0] > codes[1] {
        let why = if let FieldType::Ip = of {
            "min value cannot be greater than max value for InetAddressRange field".to_owned()
        } else {
            let [low, high] = [low, high].map(|end| end.shown(of));
            format!("min value ({low}) is greater than max value ({high})")
        };
        return Err(Unfit {
            shown: Value::Null,
            why: IndexError::illegal_argument(why).into(),
            skips: Skips::Silently,
        });
    }
    Ok(codes.concat())
}

/// The ends that an object gives, moved into the range.
fn both(
    of: &FieldType,
    name: &str,
    given: &Map<String, Value>,
    coerce: bool,
) -> Result<[End; 2], Unfit> {
    let mut ends = [None, None];
    for (param, value) in given.iter().filter(|(_, value)| !value.is_null()) {
        let unfit = |why: IndexError| Unfit {
            shown: value.clone(),
            skips: match why.kind {
                ErrorKind::IllegalArgumentException | ErrorKind::NumberFormatException => {
                    Skips::Named
                }
                _ => Skips::Not,
            },
            why: why.into(),
        };
        let refused = |why: &str| {
            let why = format!("error parsing field [{name}], {why}");
            unfit(IndexError::mapper_parsing(why))
        };
        let (side, is_in, twice) = match param.as_str() {
            "gt" | "gte" => (0, param == "gte", "invalid lower bound (gt/gte)"),
            "lt" | "lte" => (1, param == "lte", "invalid upper bound (lt/lte)"),
            _ => return Err(refused(&format!("with unknown parameter [{param}]"))),
        };
        if ends[side].is_some() {
            return Err(refused(twice));
        }
        let end = end(of, value, coerce).map_err(unfit)?;
        let end = if is_in {
            Some(end)
        } else {
            end.next(of, side == 0)
        };
        ends[side] = Some(end.ok_or_else(|| unfit(past_the_last(side == 0)))?);
    }
    let [least, most] = End::outermost(of);
    Ok([ends[0].unwrap_or(least), ends[1].unwrap_or(most)])
}

/// The error for a range that starts after the last address, or ends before the first.
#[must_use]
pub fn past_the_last(above: bool) -> IndexError {
    let why = if above {
        "Overflow: there is no greater InetAddress than ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"
    } else {
        "Underflow: there is no smaller InetAddress than 0:0:0:0:0:0:0:0"
    };
    IndexError::of_kind(ErrorKind::ArithmeticException, why)
}

/// One end as a document gives it.
fn end(of: &FieldType, value: &Value, coerce: bool) -> Result<End, IndexError> {
    given(of, value, coerce).and_then(|given| {
        End::of(&given).ok_or_else(|| IndexError::illegal_argument("no end of a range"))
    })
}

/// The value of the type `of` that a document gives as an end.
fn given(of: &FieldType, value: &Value, coerce: bool) -> Result<Indexed, IndexError> {
    if fields::is_number(of) {
        if !coerce && let Some(why) = uncoerced(of, value) {
            return Err(IndexError::illegal_argument(why));
        }
        return fields::coerce(of, value).ok_or_else(|| document::cause_of(of, value));
    }
    if value.is_object() || value.is_array() {
        return Err(document::cause_of(of, value));
    }
    let text = params::text(value);
    if let FieldType::Ip = of {
        return address(&text).map(Indexed::Keyword);
    }
    if text.starts_with("now") {
        return Err(IndexError::parse("could not read the current timestamp"));
    }
    if text.is_empty() {
        return Err(IndexError::parse("cannot parse empty date"));
    }
    let format = fields::date_format(of);
    date_math::resolve(&text, format, 0, false, &Zone::UTC).map(Indexed::Date)
}

/// The indexed form of an address.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn address(text: &str) -> Result<String, IndexError> {
    let written = Some(text).filter(|text| text.trim() == *text);
    written.and_then(ip::encode).ok_or_else(|| {
        IndexError::illegal_argument(format!("'{text}' is not an IP string literal."))
    })
}

/// The address and the length of the prefix that a block such as `10.0.0.0/8` has.
fn prefix(text: &str) -> Result<(String, u32), IndexError> {
    let illegal = |why: String| Err(IndexError::illegal_argument(why));
    let Some((base, length)) = text.split_once('/').filter(|(_, rest)| !rest.contains('/')) else {
        return illegal(format!("Expected [ip/prefix] but was [{text}]"));
    };
    let first = address(base)?;
    let shown = ip::decode(&first).unwrap_or_default();
    let is_v4 = !shown.contains(':');
    if is_v4 && base.contains(':') {
        return illegal(format!(
            "CIDR notation is not allowed with IPv6-mapped IPv4 address [{base} as it introduces ambiguity as to whether \
             the prefix length should be interpreted as a v4 prefix length or a v6 prefix length"
        ));
    }
    let number = java_number::parse_long(length).and_then(|length| i32::try_from(length).ok());
    let number = number.ok_or_else(|| IndexError::number_format(length))?;
    let most = if is_v4 { 32 } else { 128 };
    match u32::try_from(number) {
        Ok(length) if length <= most => Ok((shown, length)),
        _ => illegal(format!(
            "Illegal prefix length [{number}] in [{text}]. Must be 0-32 for IPv4 ranges, 0-128 for IPv6 ranges"
        )),
    }
}

/// The first and the last address of a block.
fn block(text: &str) -> Result<[End; 2], IndexError> {
    let (base, length) = prefix(text)?;
    let ends = ip::cidr(&format!("{base}/{length}")).and_then(|(first, last)| {
        let [first, last] = [first, last].map(|end| End::of(&Indexed::Keyword(end)));
        Some([first?, last?])
    });
    ends.ok_or_else(|| {
        IndexError::illegal_argument(format!("'{base}' is not an IP string literal."))
    })
}

/// What the `fields` of a search show of a `value`: each end that it gives as `show` writes it, and a block with its
/// address in short; `None` for what is no range.
#[must_use]
pub fn shown(of: &FieldType, value: &Value, show: &dyn Fn(&Indexed) -> Value) -> Option<Value> {
    match value {
        Value::Object(ends) => {
            let ends = ends.iter().filter(|(_, value)| !value.is_null());
            let ends = ends.map(|(param, value)| {
                let given = given(of, value, true).ok()?;
                Some((param.clone(), show(&given)))
            });
            ends.collect::<Option<Map<String, Value>>>()
                .map(Value::from)
        }
        Value::String(text) => {
            let (base, length) = prefix(text).ok()?;
            Some(format!("{base}/{length}").into())
        }
        _ => None,
    }
}

/// What `stored_fields` shows of a `value`, a range that an index took: Java's text of it, such as `[1 : 5)`, whose dates
/// are milliseconds. An end that is not given is the outermost one, and in the range.
#[must_use]
pub fn stored(of: &FieldType, value: &Value) -> Option<String> {
    let code = read(of, "", value, true).ok()?;
    let [low, high] = split(&code, of).next()?;
    let [least, most] = End::outermost(of);
    let is_out = |param| value.get(param).is_some_and(|end| !end.is_null());
    let given = |end: End, outermost: End, is_out: bool, above: bool| {
        let moved = is_out && end != outermost;
        let end = if moved { end.next(of, above)? } else { end };
        Some(match end {
            End::Address(_) => ip::decode(&end.code())?,
            end => end.shown(of),
        })
    };
    let [after, before] = ["gt", "lt"].map(is_out);
    let (low, high) = (
        given(low, least, after, false)?,
        given(high, most, before, true)?,
    );
    let [open, close] = [
        if after { '(' } else { '[' },
        if before { ')' } else { ']' },
    ];
    Some(format!("{open}{low} : {high}{close}"))
}

/// How the ranges of a document lie to that of a query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Relation {
    /// One has a value in common with it.
    #[default]
    Intersects,
    /// One is in it.
    Within,
    /// It is in one of them.
    Contains,
}

impl Relation {
    /// Whether one of a document's ranges, as [`joined`] codes them, lies so to the range from `low` to `high`, two codes.
    #[must_use]
    pub fn holds(self, ranges: &[u8], [low, high]: [&[u8]; 2]) -> bool {
        ranges.chunks_exact(low.len() * 2).any(|range| {
            let (first, last) = range.split_at(low.len());
            match self {
                Self::Intersects => first <= high && last >= low,
                Self::Within => first >= low && last <= high,
                Self::Contains => first <= low && last >= high,
            }
        })
    }
}

/// The most bytes of ranges in one text: tantivy leaves out the end of a longer value. A multiple of the length of every
/// range.
const MAX_TEXT: usize = 64_000;

/// The ranges of one document as one text, each once, in order; as several texts when they are more than one holds.
#[must_use]
pub fn joined(mut ranges: Vec<&str>) -> Vec<String> {
    ranges.sort_unstable();
    ranges.dedup();
    let length = ranges.first().map_or(1, |range| range.len());
    let texts = ranges.chunks(MAX_TEXT / length);
    texts.map(<[&str]>::concat).collect()
}

/// The ranges of `of` that `text`, one of [`joined`], holds.
pub fn split<'a>(text: &'a str, of: &'a FieldType) -> impl Iterator<Item = [End; 2]> + 'a {
    let digits = if let FieldType::Ip = of { 32 } else { 16 };
    let end = move |from: usize| End::decoded(text.get(from..from + digits)?, of);
    let starts = (0..text.len()).step_by(digits * 2);
    starts.map_while(move |from| Some([end(from)?, end(from + digits)?]))
}

#[cfg(test)]
mod tests;
