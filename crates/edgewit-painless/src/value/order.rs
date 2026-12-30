//! Java's `compareTo`.

use std::cmp::Ordering;

use super::{Object, Value, class_of};
use crate::fault::{Fault, thrown};

/// `one.compareTo(two)`.
///
/// # Errors
///
/// What Java throws for values of different classes, or that have no order.
pub fn compare(one: &Value, two: &Value) -> Result<Ordering, Fault> {
    Ok(match (one, two) {
        (Value::Bool(one), Value::Bool(two)) => one.cmp(two),
        (Value::Byte(one), Value::Byte(two)) => one.cmp(two),
        (Value::Short(one), Value::Short(two)) => one.cmp(two),
        (Value::Char(one), Value::Char(two)) => one.cmp(two),
        (Value::Int(one), Value::Int(two)) => one.cmp(two),
        (Value::Long(one), Value::Long(two)) => one.cmp(two),
        (Value::Float(one), Value::Float(two)) => doubles(f64::from(*one), f64::from(*two)),
        (Value::Double(one), Value::Double(two)) => doubles(*one, *two),
        (Value::Text(one), Value::Text(two)) => one.encode_utf16().cmp(two.encode_utf16()),
        (Value::Object(first), Value::Object(second)) => match (&**first, &**second) {
            (Object::Big(one), Object::Big(two)) => one.cmp(two),
            (Object::Time(first), Object::Time(second)) => {
                let apart = crate::time::compare(first, second);
                apart.ok_or_else(|| not_comparable(one, two))?.cmp(&0)
            }
            _ => return Err(not_comparable(one, two)),
        },
        (Value::Null, _) | (_, Value::Null) => return Err(crate::fault::null()),
        _ => return Err(not_comparable(one, two)),
    })
}

/// Java orders numbers as they are, `-0.0` before `0.0`, and what is no number last.
#[must_use]
pub fn doubles(one: f64, two: f64) -> Ordering {
    match (one.is_nan(), two.is_nan()) {
        (false, false) => one.total_cmp(&two),
        (one, two) => one.cmp(&two),
    }
}

fn not_comparable(one: &Value, two: &Value) -> Fault {
    let is_ordered = !matches!(one, Value::Object(_));
    let (from, to) = if is_ordered {
        (class_of(two), class_of(one))
    } else {
        (class_of(one), "java.lang.Comparable".to_owned())
    };
    wrong_class(&from, &to)
}

/// What Java says when a value is not of the class that it has to be.
#[must_use]
pub fn wrong_class(from: &str, to: &str) -> Fault {
    let why = format!(
        "class {from} cannot be cast to class {to} ({from} and {to} are in module java.base of loader 'bootstrap')"
    );
    thrown("ClassCastException", why)
}
