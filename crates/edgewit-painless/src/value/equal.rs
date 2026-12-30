//! Java's `equals` and `hashCode`.

use std::rc::Rc;

use num_traits::AsPrimitive;

use super::{
    Object, Value, View,
    items::{entries, key},
    walk,
};
use crate::map::Map;

/// Whether two values are one: the same object, or equal numbers of one type.
#[must_use]
pub fn same(one: &Value, two: &Value) -> bool {
    match (one, two) {
        (Value::Object(one), Value::Object(two)) => Rc::ptr_eq(one, two),
        _ => equal(one, two),
    }
}

/// `one.equals(two)`, which nothing equals but nothing.
#[must_use]
pub fn equal(one: &Value, two: &Value) -> bool {
    match (one, two) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(one), Value::Bool(two)) => one == two,
        (Value::Byte(one), Value::Byte(two)) => one == two,
        (Value::Short(one), Value::Short(two)) => one == two,
        (Value::Char(one), Value::Char(two)) => one == two,
        (Value::Int(one), Value::Int(two)) => one == two,
        (Value::Long(one), Value::Long(two)) => one == two,
        (Value::Float(one), Value::Float(two)) => float_bits(*one) == float_bits(*two),
        (Value::Double(one), Value::Double(two)) => double_bits(*one) == double_bits(*two),
        (Value::Text(one), Value::Text(two)) => {
            one.len() == two.len() && walk::written(one.len()) && one == two
        }
        (Value::Object(one), Value::Object(two)) => {
            Rc::ptr_eq(one, two) || walk::deeper(|| equal_in(one, two))
        }
        _ => false,
    }
}

fn equal_in(one: &Object, two: &Object) -> bool {
    match (one, two) {
        (Object::List(_, one), Object::List(_, two)) => {
            let (one, two) = (one.borrow(), two.borrow());
            one.len() == two.len() && one.iter().zip(two.iter()).all(|(one, two)| equal(one, two))
        }
        (Object::Map(_, one), Object::Map(_, two)) => {
            let (one, two) = (one.borrow(), two.borrow());
            one.len() == two.len()
                && one.entries().all(|entry| {
                    find(&two, &entry.key).is_some_and(|value| equal(&value, &entry.value))
                })
        }
        (Object::Set(_, one), Object::Set(_, two)) => {
            let (one, two) = (one.borrow(), two.borrow());
            one.len() == two.len() && one.keys().all(|key| find(&two, key).is_some())
        }
        (Object::Entry(key, value, _), Object::Entry(other_key, other, _)) => {
            equal(key, other_key) && equal(&value.borrow(), &other.borrow())
        }
        // The keys of a map are a set, whichever kind it is.
        (Object::View(View::Keys | View::Entries, _) | Object::Set(..), _) => {
            let (Some(one), Some(two)) = (as_set(one), as_set(two)) else {
                return false;
            };
            one.len() == two.len()
                && one
                    .iter()
                    .all(|item| two.iter().any(|other| equal(item, other)))
        }
        (Object::Point(one, other), Object::Point(two, another)) => {
            double_bits(*one) == double_bits(*two) && double_bits(*other) == double_bits(*another)
        }
        (Object::Bytes(one), Object::Bytes(two)) => walk::written(one.len()) && one == two,
        (Object::Big(one), Object::Big(two)) => one == two,
        (Object::Time(one), Object::Time(two)) => one == two,
        (Object::Optional(_, one), Object::Optional(_, two)) => match (one, two) {
            (Some(one), Some(two)) => equal(one, two),
            (one, two) => one.is_none() && two.is_none(),
        },
        _ => false,
    }
}

fn as_set(of: &Object) -> Option<Vec<Value>> {
    match of {
        Object::Set(_, map) => Some(map.borrow().keys().cloned().collect()),
        Object::View(View::Keys, map) => Some(entries(map).iter().filter_map(key).collect()),
        Object::View(View::Entries, map) => Some(entries(map)),
        _ => None,
    }
}

/// The value of `key`, looked for without the ordering of a sorted map.
fn find(map: &Map, key: &Value) -> Option<Value> {
    if map.kept() == crate::map::Kept::Sorted {
        let mut entries = map.entries();
        return entries
            .find(|entry| equal(&entry.key, key))
            .map(|entry| entry.value.clone());
    }
    let mut unused = |_: &Value, _: &Value| Ok(std::cmp::Ordering::Equal);
    map.get(key, &mut unused).ok().flatten()
}

/// The bits of a number, with one pattern for everything that is no number.
fn float_bits(of: f32) -> u32 {
    if of.is_nan() {
        0x7fc0_0000
    } else {
        of.to_bits()
    }
}

fn double_bits(of: f64) -> u64 {
    if of.is_nan() {
        0x7ff8_0000_0000_0000
    } else {
        of.to_bits()
    }
}

/// `of.hashCode()`, and 0 for nothing.
#[must_use]
pub fn hash(of: &Value) -> i32 {
    let len = if let Value::Text(of) = of {
        of.len()
    } else {
        1
    };
    if !walk::written(len) {
        return 0;
    }
    match of {
        Value::Null => 0,
        Value::Bool(of) => {
            if *of {
                1231
            } else {
                1237
            }
        }
        Value::Byte(of) => i32::from(*of),
        Value::Short(of) => i32::from(*of),
        Value::Char(of) => i32::from(*of),
        Value::Int(of) => *of,
        Value::Long(of) => folded(of.cast_unsigned()),
        Value::Float(of) => float_bits(*of).cast_signed(),
        Value::Double(of) => folded(double_bits(*of)),
        Value::Text(of) => of
            .encode_utf16()
            .fold(0, |hash: i32, unit| step(hash, i32::from(unit))),
        Value::Object(of) => walk::deeper(|| hash_in(of)),
    }
}

fn step(hash: i32, next: i32) -> i32 {
    hash.wrapping_mul(31).wrapping_add(next)
}

fn folded(of: u64) -> i32 {
    let half: u32 = (of ^ (of >> 32)).as_();
    half.cast_signed()
}

fn hash_in(of: &Rc<Object>) -> i32 {
    let sum = |one: i32, two: i32| one.wrapping_add(two);
    match &**of {
        Object::List(_, items) => items
            .borrow()
            .iter()
            .fold(1, |so_far, item| step(so_far, hash(item))),
        Object::Map(_, map) => {
            let map = map.borrow();
            let entries = map.entries();
            entries
                .map(|entry| hash(&entry.key) ^ hash(&entry.value))
                .fold(0, sum)
        }
        Object::Set(_, map) => map.borrow().keys().map(hash).fold(0, sum),
        Object::View(View::Keys | View::Entries, _) => {
            as_set(of).unwrap_or_default().iter().map(hash).fold(0, sum)
        }
        Object::Entry(key, value, _) => hash(key) ^ hash(&value.borrow()),
        Object::Optional(_, of) => of.as_ref().map_or(0, hash),
        Object::Point(lat, lon) => step(folded(double_bits(*lat)), folded(double_bits(*lon))),
        Object::Big(of) => {
            let (sign, digits) = of.to_u32_digits();
            let hash = digits.iter().rev();
            let hash = hash.fold(0, |hash, digit| step(hash, digit.cast_signed()));
            if sign == num_bigint::Sign::Minus {
                hash.wrapping_neg()
            } else {
                hash
            }
        }
        Object::Time(of) => of
            .hash()
            .unwrap_or_else(|| hash(&Value::text(crate::time::text(of)))),
        Object::Plain(_, number) => number.get(),
        // Java numbers its objects by chance; where this one lies does as well.
        _ => folded(Rc::as_ptr(of).addr().as_()),
    }
}
