//! `convert` (ADR 0416): what each of its functions makes of a value, a text or `NULL` as the plugin does.

use serde_json::Value;

use super::{Table, names::written};
use crate::{
    breaker,
    java_number::parse_double,
    java_time::Pattern,
    mapping::FieldType,
    ppl::{
        command::{Conversion, Convert, To},
        refused,
    },
    sql::{
        SqlError,
        expression::{Dialect, strftime},
        memory::{self, Kept},
    },
};

/// How `ctime` and `mktime` write a time where no `timeformat` says it.
const FORMAT: &str = "%m/%d/%Y %H:%M:%S";

/// What `mktime` reads for each specifier, as Java's date patterns write it.
const READ: &[(char, &str)] = &[
    ('Y', "yyyy"),
    ('y', "yy"),
    ('m', "MM"),
    ('B', "MMMM"),
    ('b', "MMM"),
    ('d', "dd"),
    ('H', "HH"),
    ('I', "hh"),
    ('M', "mm"),
    ('S', "ss"),
    ('p', "a"),
    ('T', "HH:mm:ss"),
    ('F', "yyyy-MM-dd"),
    ('%', "'%'"),
];

impl Table {
    pub(super) fn converted(mut self, convert: &Convert) -> Result<Self, SqlError> {
        let mut read: Vec<&str> = Vec::new();
        let mut named: Vec<&str> = Vec::new();
        for Conversion { field, name, .. } in &convert.each {
            let semantic = |message: String| refused("SemanticCheckException", message);
            if read.contains(&field.as_str()) {
                return Err(semantic(format!(
                    "Field '{field}' cannot be converted more than once"
                )));
            }
            read.push(field);
            let Some(name) = name.as_deref().filter(|name| name != field) else {
                continue;
            };
            if named.contains(&name) {
                return Err(semantic(format!(
                    "AS name '{name}' is used multiple times in convert"
                )));
            }
            if self.has(name) {
                return Err(semantic(format!(
                    "AS name '{name}' conflicts with existing field"
                )));
            }
            named.push(name);
        }
        let format = convert.format.as_deref().unwrap_or(FORMAT).trim();
        let pattern = pattern(format);
        let mut kept = Kept::default();
        for Conversion { to, field, name } in &convert.each {
            let from = self.field(field)?.kind;
            let is_new = name.as_ref().is_some_and(|name| name != field);
            let name = name.as_ref().unwrap_or(field);
            if *to == To::Same {
                if is_new {
                    for row in &mut self.rows {
                        let value = row.get(field).cloned().unwrap_or_default();
                        kept.grew(breaker::size_of(&value), "convert", Dialect::Ppl)?;
                        row.insert(name.clone(), value);
                    }
                    self.set(name, from);
                }
                continue;
            }
            if matches!(from.core(), "IP" | "ARRAY" | "STRUCT") {
                return Err(refused(
                    "ExpressionEvaluationException",
                    format!(
                        "{} function expects {{[ANY]|[]}}, but got [{}]",
                        to.name().to_uppercase(),
                        from.core()
                    ),
                ));
            }
            memory::check(Dialect::Ppl)?;
            for row in &mut self.rows {
                // Of several values, the first one.
                let value = match row.get(field) {
                    Some(Value::Array(values)) => values.first(),
                    value => value,
                };
                let value = value.and_then(|value| converted(*to, value, format, pattern.as_ref()));
                kept.grew(size_of::<Value>(), "convert", Dialect::Ppl)?;
                row.insert(name.clone(), value.unwrap_or_default());
            }
            let kind = if *to == To::Ctime {
                FieldType::Keyword
            } else {
                FieldType::Double
            };
            if is_new {
                self.set(name, kind);
            } else {
                self.retype(name, &kind.into());
            }
        }
        Ok(self)
    }
}

fn converted(to: To, value: &Value, format: &str, pattern: Option<&Pattern>) -> Option<Value> {
    if to == To::Ctime {
        let seconds = value
            .as_f64()
            .or_else(|| parse_double(text(value)?.trim()))?;
        if format.is_empty() {
            return None;
        }
        return Some(strftime::shown(seconds, format)?.into());
    }
    if let Some(number) = value.as_f64() {
        return Some(number.into());
    }
    let text = text(value)?;
    let text = text.trim();
    let number = match to {
        To::Auto => kilobytes(text).or_else(|| number(text)),
        To::Num => number(text),
        To::Memk => kilobytes(text),
        To::Rmcomma if text.contains(|letter: char| letter.is_ascii_alphabetic()) => None,
        To::Rmcomma => parse_double(&text.replace(',', "")),
        To::Rmunit => parse_double(&text[..leading(text)?]),
        To::Dur2sec => parse_double(text).or_else(|| duration(text)),
        To::Mstime => parse_double(text).or_else(|| minutes(text)),
        To::Mktime => parse_double(text).or_else(|| {
            let millis = pattern?.parse(text)?.utc();
            Some(num_traits::AsPrimitive::<f64>::as_(millis.div_euclid(1000)))
        }),
        To::Ctime | To::Same => None,
    };
    number.map(Value::from)
}

/// A value as Java's `toString` writes it.
fn text(value: &Value) -> Option<String> {
    match value {
        Value::Bool(value) => Some(value.to_string()),
        Value::String(text) => Some(text.clone()),
        value => written(value).as_str().map(str::to_owned),
    }
}

/// How long the number is that `text` starts with: digits with a point and an exponent.
fn leading(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let digits = |from: usize| {
        let rest = bytes.get(from..).unwrap_or_default();
        rest.iter().take_while(|byte| byte.is_ascii_digit()).count()
    };
    let sign = |at: usize| usize::from(matches!(bytes.get(at), Some(b'+' | b'-')));
    let start = sign(0);
    let whole = digits(start);
    let mut end = start + whole;
    if bytes.get(end) == Some(&b'.') {
        let places = digits(end + 1);
        if whole == 0 && places == 0 {
            return None;
        }
        end += 1 + places;
    } else if whole == 0 {
        return None;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let from = end + 1 + sign(end + 1);
        let power = digits(from);
        if power > 0 {
            end = from + power;
        }
    }
    Some(end)
}

/// A number, one with commas between its digits, or one before a unit.
fn number(text: &str) -> Option<f64> {
    let rest = text.strip_prefix(['+', '-']).unwrap_or(text);
    if !rest.starts_with(|letter: char| letter.is_ascii_digit() || letter == '.') {
        return None;
    }
    if let Some(number) = parse_double(text) {
        return Some(number);
    }
    if text.contains(',')
        && let Some(number) = parse_double(&text.replace(',', ""))
    {
        return Some(number);
    }
    let (number, unit) = text.split_at(leading(text)?);
    let is_unit = unit
        .trim()
        .starts_with(|letter: char| !letter.is_numeric() && letter != '.');
    is_unit.then(|| parse_double(number))?
}

/// `1.5m` in kilobytes; without a unit, or with `k`, the number itself.
fn kilobytes(text: &str) -> Option<f64> {
    let (number, times) = match text.as_bytes().last()? {
        b'k' | b'K' => (&text[..text.len() - 1], 1.0),
        b'm' | b'M' => (&text[..text.len() - 1], 1024.0),
        b'g' | b'G' => (&text[..text.len() - 1], 1_048_576.0),
        _ => (text, 1.0),
    };
    let digits = number.strip_prefix(['+', '-']).unwrap_or(number);
    let is_plain = digits.starts_with(|letter: char| letter.is_ascii_digit())
        && leading(number)? == number.len()
        && !number.contains(['e', 'E']);
    is_plain.then(|| Some(parse_double(number)? * times))?
}

/// The number of one or two digits, less than `most`.
fn part(text: &str, most: u32) -> Option<f64> {
    let is_short = (1..=2).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit());
    let number = text.parse::<u32>().ok().filter(|_| is_short)?;
    (number < most).then(|| number.into())
}

/// `[days+]hours:minutes:seconds` in seconds.
fn duration(text: &str) -> Option<f64> {
    let (days, time) = text.split_once('+').unwrap_or(("0", text));
    let is_number = !days.is_empty() && days.bytes().all(|byte| byte.is_ascii_digit());
    let days = days.parse::<i32>().ok().filter(|_| is_number)?;
    let mut parts = time.split(':');
    let hours = part(parts.next()?, 24)?;
    let minutes = part(parts.next()?, 60)?;
    let seconds = part(parts.next()?, 60)?;
    let is_all = parts.next().is_none();
    is_all.then(|| f64::from(days) * 86_400.0 + hours * 3600.0 + minutes * 60.0 + seconds)
}

/// `[minutes:]seconds[.thousandths]` in seconds.
fn minutes(text: &str) -> Option<f64> {
    let (minutes, rest) = text.split_once(':').unwrap_or(("0", text));
    let (seconds, thousandths) = rest.split_once('.').unwrap_or((rest, "0"));
    let is_short = (1..=3).contains(&thousandths.len())
        && thousandths.bytes().all(|byte| byte.is_ascii_digit());
    let millis = format!("{thousandths:0<3}").parse::<u32>().ok()?;
    let whole = part(minutes, 100)? * 60.0 + part(seconds, 60)?;
    is_short.then(|| whole + f64::from(millis) / 1000.0)
}

/// `format` as Java reads it, `None` where that is no pattern.
fn pattern(format: &str) -> Option<Pattern> {
    let mut out = String::new();
    let mut letters = format.chars().peekable();
    while let Some(letter) = letters.next() {
        let next = letters.peek().filter(|_| letter == '%');
        let known = next.and_then(|next| READ.iter().find(|(name, _)| name == next));
        if let Some((_, java)) = known {
            out.push_str(java);
            letters.next();
        } else {
            out.push(letter);
        }
    }
    // Java reads a date and a time of day, and fills nothing in.
    let has = |parts: &[&str]| parts.iter().any(|part| out.contains(part));
    let is_whole = has(&["yy"]) && has(&["MM"]) && has(&["dd"]) && has(&["HH", "a"]);
    Pattern::new(&out).map(Pattern::smart).filter(|_| is_whole)
}

#[cfg(test)]
mod tests;
