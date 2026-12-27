//! What a field has to be, and how the modifiers of a field, such as `contains` in `user|contains`, change that.

use std::{fmt, net::IpAddr};

use base64::{Engine, engine::general_purpose::STANDARD};
use regex::{Regex, RegexBuilder};
use serde_json::{Number, Value};

use crate::{Refused, text::Pattern};

/// The most memory of a compiled regular expression, in bytes: a detector has many.
const LARGEST_REGEX: usize = 1 << 20;

/// The most dashes that `windash` changes: each doubles the values.
const MOST_DASHES: usize = 5;

/// What one value of a field is held against.
#[derive(Debug, Clone)]
pub enum Test {
    Text(Pattern),
    Number(Number),
    Bool(bool),
    /// There is no value.
    Missing,
    Regex {
        written: String,
        whole: Regex,
    },
    Network {
        written: String,
        address: IpAddr,
        prefix: u8,
    },
    Compared(Order, f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

/// A value and what modifiers made of it: any of these.
pub type Tests = Vec<Test>;

fn unfit(modifier: &str) -> Refused {
    Refused::of(
        "SigmaTypeError",
        format!("Modifier {modifier} incompatible to the type of the value"),
    )
}

fn invalid(reason: impl Into<String>) -> Refused {
    Refused::of("SigmaValueError", reason)
}

impl Test {
    /// The value in a rule.
    pub fn parse(value: &Value) -> Result<Self, Refused> {
        match value {
            Value::Null => Ok(Self::Missing),
            Value::Bool(value) => Ok(Self::Bool(*value)),
            Value::Number(number) => Ok(Self::Number(number.clone())),
            Value::String(text) => Ok(Self::Text(Pattern::parse(text))),
            Value::Array(_) | Value::Object(_) => Err(invalid("Unexpected Values")),
        }
    }

    /// What the modifier `name` makes of it. `is_first` says whether no other was applied before.
    pub fn modified(self, name: &str, is_first: bool) -> Result<Tests, Refused> {
        let one = match (name, self) {
            // An empty text is in every value.
            ("contains" | "startswith" | "endswith", Self::Text(text))
                if text.as_plain() == Some("") =>
            {
                return Err(invalid(format!(
                    "Cannot create rule with empty string and given modifier(s): [{name}]"
                )));
            }
            ("contains", Self::Text(text)) => Self::Text(text.after_anything().before_anything()),
            ("startswith", Self::Text(text)) => Self::Text(text.before_anything()),
            ("endswith", Self::Text(text)) => Self::Text(text.after_anything()),
            ("contains", Self::Regex { written, .. }) => {
                Self::regex(&before_anything(after_anything(written)))?
            }
            ("startswith", Self::Regex { written, .. }) => Self::regex(&before_anything(written))?,
            ("endswith", Self::Regex { written, .. }) => Self::regex(&after_anything(written))?,
            ("wide", Self::Text(text)) => Self::Text(text.map(wide)),
            ("base64", Self::Text(text)) => {
                Self::Text(Pattern::plain(STANDARD.encode(hidden(&text)?)))
            }
            ("base64offset", Self::Text(text)) => return Ok(at_offsets(hidden(&text)?)),
            ("windash", Self::Text(text)) => return dashes(&text),
            ("re" | "cidr", _) if !is_first => {
                return Err(invalid(format!(
                    "The modifier {name} is only applicable to unmodified values"
                )));
            }
            ("cidr", Self::Text(text)) => {
                Self::network(text.as_plain().ok_or_else(|| unfit(name))?)?
            }
            ("lt", Self::Number(number)) => Self::compared(Order::Less, &number),
            ("lte", Self::Number(number)) => Self::compared(Order::LessOrEqual, &number),
            ("gt", Self::Number(number)) => Self::compared(Order::Greater, &number),
            ("gte", Self::Number(number)) => Self::compared(Order::GreaterOrEqual, &number),
            (
                "contains" | "startswith" | "endswith" | "wide" | "base64" | "base64offset"
                | "windash" | "cidr" | "lt" | "lte" | "gt" | "gte",
                _,
            ) => return Err(unfit(name)),
            _ => {
                return Err(Refused::of(
                    "SigmaModifierError",
                    format!("Unknown modifier {name}"),
                ));
            }
        };
        Ok(vec![one])
    }

    fn compared(order: Order, number: &Number) -> Self {
        Self::Compared(order, number.as_f64().unwrap_or(f64::NAN))
    }

    /// The regular expression `written`, which the whole of a value has to match, as in OpenSearch.
    pub fn regex(written: &str) -> Result<Self, Refused> {
        let whole = RegexBuilder::new(&format!("^(?:{written})$"))
            .dot_matches_new_line(true)
            .size_limit(LARGEST_REGEX)
            .build()
            .map_err(|err| {
                Refused::of(
                    "SigmaRegularExpressionError",
                    format!("Regular expression '{written}' is invalid: {err}"),
                )
            })?;
        Ok(Self::Regex {
            written: written.to_owned(),
            whole,
        })
    }

    fn network(written: &str) -> Result<Self, Refused> {
        let (address, prefix) = match written.split_once('/') {
            Some((address, prefix)) => (address, prefix.parse().ok()),
            None => (written, Some(u8::MAX)),
        };
        let address: Option<IpAddr> = address.parse().ok();
        let network = address.zip(prefix).and_then(|(address, prefix)| {
            let longest = if address.is_ipv4() { 32 } else { 128 };
            // Without a prefix it is the one address.
            let prefix = if prefix == u8::MAX { longest } else { prefix };
            (prefix <= longest).then_some((address, prefix))
        });
        let (address, prefix) =
            network.ok_or_else(|| Refused::of("SigmaTypeError", "Invalid CIDR expression"))?;
        Ok(Self::Network {
            written: written.to_owned(),
            address,
            prefix,
        })
    }

    /// Whether `value`, which is one value of a field and not `null`, is what is asked for.
    #[must_use]
    pub fn matches(&self, value: &Value) -> bool {
        match self {
            Self::Text(pattern) => match value {
                Value::String(text) => pattern.matches(text),
                other => pattern.matches(&other.to_string()),
            },
            Self::Number(number) => {
                let same = number.as_f64().zip(number_of(value));
                same.is_some_and(|(asked, value)| asked.total_cmp(&value).is_eq())
            }
            Self::Bool(asked) => match value {
                Value::Bool(value) => value == asked,
                Value::String(text) => *text == asked.to_string(),
                _ => false,
            },
            Self::Missing => false,
            Self::Regex { whole, .. } => match value {
                Value::String(text) => whole.is_match(text),
                other => whole.is_match(&other.to_string()),
            },
            Self::Network {
                address, prefix, ..
            } => {
                let value: Option<IpAddr> = value.as_str().and_then(|text| text.parse().ok());
                value.is_some_and(|value| is_in(value, *address, *prefix))
            }
            Self::Compared(order, asked) => number_of(value).is_some_and(|value| match order {
                Order::Less => value < *asked,
                Order::LessOrEqual => value <= *asked,
                Order::Greater => value > *asked,
                Order::GreaterOrEqual => value >= *asked,
            }),
        }
    }
}

/// As it stands in a query string, behind the name of the field.
impl fmt::Display for Test {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(pattern) => f.write_str(&pattern.query()),
            Self::Number(number) => number.fmt(f),
            Self::Bool(value) => value.fmt(f),
            Self::Missing => f.write_str("(NOT [* TO *])"),
            Self::Regex { written, .. } => {
                let written = written.replace('\\', "\\\\").replace('"', "\\\"");
                write!(f, "/{}/", written.replace(' ', "_ws_"))
            }
            Self::Network { written, .. } => write!(f, "\"{written}\""),
            Self::Compared(order, number) => {
                let order = match order {
                    Order::Less => "<",
                    Order::LessOrEqual => "<=",
                    Order::Greater => ">",
                    Order::GreaterOrEqual => ">=",
                };
                write!(f, "{order}{number}")
            }
        }
    }
}

fn number_of(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

/// Whether `value` has the first `prefix` bits of `network`.
fn is_in(value: IpAddr, network: IpAddr, prefix: u8) -> bool {
    let bits = |address: IpAddr| match address {
        IpAddr::V4(address) => (u128::from(address.to_bits()) << 96, true),
        IpAddr::V6(address) => (address.to_bits(), false),
    };
    let ((value, value_is_v4), (network, network_is_v4)) =
        (bits(value.to_canonical()), bits(network));
    let differ = (value ^ network).leading_zeros();
    value_is_v4 == network_is_v4 && differ >= u32::from(prefix)
}

fn after_anything(regex: String) -> String {
    if regex.starts_with(".*") || regex.starts_with('^') {
        regex
    } else {
        format!(".*{regex}")
    }
}

fn before_anything(regex: String) -> String {
    if regex.ends_with(".*") || regex.ends_with('$') {
        regex
    } else {
        format!("{regex}.*")
    }
}

/// The bytes that are hidden in Base64.
fn hidden(text: &Pattern) -> Result<&[u8], Refused> {
    let plain = text.as_plain();
    let plain =
        plain.ok_or_else(|| invalid("Base64 encoding of strings with wildcards is not allowed"))?;
    Ok(plain.as_bytes())
}

/// `text` as Windows writes it in memory: two bytes for each character.
fn wide(text: &str) -> String {
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `bytes` in Base64, for each of the three places where they can start in what was encoded. What depends on the bytes
/// around them is left out.
fn at_offsets(bytes: &[u8]) -> Tests {
    let at = |offset: usize| {
        let mut padded = vec![b' '; offset];
        padded.extend_from_slice(bytes);
        let encoded = STANDARD.encode(&padded);
        let start = [0, 2, 3][offset];
        let end = encoded.len() - [0, 3, 2][padded.len() % 3];
        let known = encoded.get(start..end).unwrap_or_default();
        Test::Text(Pattern::plain(known.to_owned()))
    };
    (0..3).map(at).collect()
}

/// `text` with `-` and with `/` in each place where an option of a Windows command starts.
fn dashes(text: &Pattern) -> Result<Tests, Refused> {
    let plain = text.as_plain().ok_or_else(|| unfit("windash"))?;
    let mut found = vec![String::new()];
    let mut before = ' ';
    let mut changed = 0;
    let mut rest = plain.chars().peekable();
    while let Some(char) = rest.next() {
        let is_word = |char: char| char.is_alphanumeric() || char == '_';
        let starts = !is_word(before) && rest.peek().is_some_and(|next| is_word(*next));
        if matches!(char, '-' | '/') && starts {
            changed += 1;
            if changed > MOST_DASHES {
                return Err(invalid(format!(
                    "A value with windash has at most {MOST_DASHES} options in Edgewit"
                )));
            }
            let with = |dash: char| found.iter().map(move |text| format!("{text}{dash}"));
            found = with('-').chain(with('/')).collect();
        } else {
            for text in &mut found {
                text.push(char);
            }
        }
        before = char;
    }
    let found = found.into_iter();
    Ok(found.map(|text| Test::Text(Pattern::plain(text))).collect())
}

#[cfg(test)]
mod tests;
