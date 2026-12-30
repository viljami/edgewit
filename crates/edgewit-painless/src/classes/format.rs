//! `String.format`.

use std::fmt::Write as _;

use self::spec::Spec;
use super::decimals::{general, grouped, plain, scientific};
use crate::{
    fault::{Fault, thrown},
    run::Run,
    value::{Value, class_of, hash, letter, show},
};

mod spec;

/// The widest that a value may be written: one value is counted as memory only afterwards.
const WIDEST: usize = 100_000;

/// `String.format(pattern, given)`.
pub(super) fn format(run: &mut Run<'_>, pattern: &str, given: &[Value]) -> Result<String, Fault> {
    // Java reads the whole pattern before it writes anything.
    let (mut parts, mut rest) = (Vec::new(), pattern);
    while let Some(at) = rest.find('%') {
        let (spec, end) = spec::read(&rest[at + 1..])?;
        parts.push((&rest[..at], spec));
        run.step()?;
        run.fits(parts.len() * size_of::<(&str, Spec)>())?;
        rest = &rest[at + 1 + end..];
    }
    let (mut to, mut next, mut last) = (String::new(), 0, None);
    for (before, spec) in parts {
        run.step()?;
        run.fits(to.len() + before.len())?;
        to.push_str(before);
        if matches!(spec.letter, 'n' | '%') {
            to.push_str(&padded(
                if spec.letter == 'n' { "\n" } else { "%" }.to_owned(),
                &spec,
            ));
            continue;
        }
        let place = if spec.is_same {
            last
        } else if spec.place > 0 {
            Some(spec.place - 1)
        } else {
            next += 1;
            Some(next - 1)
        };
        let value = place.and_then(|place| given.get(place)).ok_or_else(|| {
            let why = format!("Format specifier '{}'", spec.shown());
            thrown("MissingFormatArgumentException", why)
        })?;
        last = place;
        let text = written(value, &spec)?;
        run.fits(to.len() + text.len())?;
        to.push_str(&text);
    }
    to.push_str(rest);
    Ok(to)
}

fn written(value: &Value, spec: &Spec) -> Result<String, Fault> {
    let kind = spec.letter.to_ascii_lowercase();
    if kind == 's' {
        // No class of the language writes itself.
        spec.refuse("#")?;
    }
    let text = match kind {
        's' => cut(show(value), spec),
        'b' => cut(
            match value {
                Value::Null => "false".to_owned(),
                Value::Bool(truth) => truth.to_string(),
                _ => "true".to_owned(),
            },
            spec,
        ),
        'h' if !value.is_null() => cut(format!("{:x}", hash(value)), spec),
        _ if value.is_null() => "null".to_owned(),
        'c' => char_of(value).ok_or_else(|| wrong(spec, value))?,
        'd' | 'o' | 'x' => {
            if kind != 'd' {
                spec.refuse("( +")?;
            }
            let whole = whole(value, kind, spec).ok_or_else(|| wrong(spec, value))?;
            return Ok(cased(whole, spec));
        }
        _ => {
            let text = fraction(value, kind, spec).ok_or_else(|| wrong(spec, value))?;
            return Ok(cased(text, spec));
        }
    };
    Ok(cased(padded(text, spec), spec))
}

fn cased(text: String, spec: &Spec) -> String {
    if spec.letter.is_ascii_uppercase() {
        text.to_uppercase()
    } else {
        text
    }
}

fn cut(text: String, spec: &Spec) -> String {
    match spec.precision {
        Some(most) => text.chars().take(most).collect(),
        None => text,
    }
}

fn padded(text: String, spec: &Spec) -> String {
    let missing = spec
        .width
        .unwrap_or(0)
        .saturating_sub(super::text::len(&text));
    if spec.has('-') {
        return text + &" ".repeat(missing);
    }
    " ".repeat(missing) + &text
}

fn wrong(spec: &Spec, value: &Value) -> Fault {
    let kind = spec.letter.to_ascii_lowercase();
    let why = format!("{kind} != {}", class_of(value));
    thrown("IllegalFormatConversionException", why)
}

fn char_of(value: &Value) -> Option<String> {
    match value {
        Value::Char(unit) => Some(letter(*unit).to_string()),
        Value::Byte(_) | Value::Short(_) | Value::Int(_) => {
            let point = u32::try_from(value.as_int()?).ok()?;
            Some(char::from_u32(point)?.to_string())
        }
        _ => None,
    }
}

/// Puts a sign before a number, and zeros or spaces up to its width.
fn signed(is_less: bool, digits: String, spec: &Spec) -> String {
    let digits = if spec.has(',') {
        grouped(&digits)
    } else {
        digits
    };
    let (before, after) = match is_less {
        true if spec.has('(') => ("(", ")"),
        true => ("-", ""),
        false if spec.has('+') => ("+", ""),
        false if spec.has(' ') => (" ", ""),
        false => ("", ""),
    };
    let len = before.len() + digits.len() + after.len();
    let zeros = if spec.has('0') {
        spec.width.unwrap_or(0).saturating_sub(len)
    } else {
        0
    };
    let mut text = before.to_owned();
    let _ = write!(text, "{}{digits}{after}", "0".repeat(zeros));
    padded(text, spec)
}

fn whole(value: &Value, kind: char, spec: &Spec) -> Option<String> {
    if matches!(value, Value::Char(_) | Value::Float(_) | Value::Double(_)) {
        return None;
    }
    let number = value.as_long()?;
    if kind == 'd' {
        return Some(signed(number < 0, number.unsigned_abs().to_string(), spec));
    }
    // Without a sign, in as many bits as the number has.
    let bits = number.cast_unsigned();
    let bits = match value {
        Value::Byte(_) => bits & 0xff,
        Value::Short(_) => bits & 0xffff,
        Value::Int(_) => bits & 0xffff_ffff,
        _ => bits,
    };
    let is_marked = spec.has('#');
    let digits = if kind == 'x' {
        format!("{}{bits:x}", if is_marked { "0x" } else { "" })
    } else {
        format!("{}{bits:o}", if is_marked { "0" } else { "" })
    };
    Some(signed(false, digits, spec))
}

fn fraction(value: &Value, kind: char, spec: &Spec) -> Option<String> {
    let number = match value {
        Value::Float(number) => crate::value::show_float(*number).parse().ok()?,
        Value::Double(number) => *number,
        _ => return None,
    };
    if !number.is_finite() {
        let text = if number.is_nan() { "NaN" } else { "Infinity" };
        let flags = spec.flags.replace(['0', ','], "");
        let spec = Spec {
            flags,
            width: spec.width,
            ..Spec::default()
        };
        return Some(signed(number < 0.0, text.to_owned(), &spec));
    }
    let places = spec.precision.unwrap_or(6);
    let size = number.abs();
    let digits = match kind {
        'f' => plain(size, places),
        'e' => scientific(size, places),
        _ => general(size, places),
    };
    Some(signed(number.is_sign_negative(), digits, spec))
}
