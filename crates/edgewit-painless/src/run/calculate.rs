//! Java's arithmetic, and Painless's for values whose types are not known.

use std::cmp::Ordering;

use num_traits::{AsPrimitive, Signed as _, ToPrimitive as _};

use super::{Run, dynamic::nothing_on};
use crate::{
    ast::Op,
    fault::{Fault, null, thrown},
    types::{Num, Type},
    value::{Object, Value, class_of, equal, same, show},
};

fn cast_fault(why: String) -> Fault {
    thrown("ClassCastException", why)
}

/// `+of`, `-of` and `~of`.
pub(super) fn unary(op: Op, of: &Type, value: &Value) -> Result<Value, Fault> {
    if value.is_null() {
        return Err(if *of == Type::Def {
            nothing_on("args[0]")
        } else {
            null()
        });
    }
    let sign = op.names().0;
    let fits = match value {
        Value::Bool(_) => false,
        Value::Float(_) | Value::Double(_) => op != Op::BitNot,
        _ => value.num().is_some(),
    };
    if !fits {
        let simple = match value {
            Value::Bool(_) => Some("boolean"),
            _ => value.num().map(|num| num.names().0),
        };
        return Err(cast_fault(match simple {
            Some(simple) if op == Op::BitNot => format!("Cannot apply not [~] to type [{simple}]"),
            Some(simple) => format!("Cannot apply [{sign}] operation to type [{simple}]"),
            None => {
                let class = class_of(value);
                format!("Cannot apply [{sign}] operation to type [{class}].")
            }
        }));
    }
    let wide = value.num().map_or(Num::Int, |num| num.max(Num::Int));
    Ok(match (op, value.number_as(wide)) {
        (Op::Sub, Value::Int(of)) => Value::Int(of.wrapping_neg()),
        (Op::Sub, Value::Long(of)) => Value::Long(of.wrapping_neg()),
        (Op::Sub, Value::Float(of)) => Value::Float(-of),
        (Op::Sub, Value::Double(of)) => Value::Double(-of),
        (Op::BitNot, Value::Int(of)) => Value::Int(!of),
        (Op::BitNot, Value::Long(of)) => Value::Long(!of),
        (_, value) => value,
    })
}

impl Run<'_> {
    /// `left op right`, done in `of`.
    pub(super) fn calculate(
        &mut self,
        op: Op,
        of: &Type,
        left: Value,
        right: Value,
    ) -> Result<Value, Fault> {
        if *of != Type::Def {
            return known(op, &left, &right);
        }
        if left.is_null() || right.is_null() {
            if op == Op::Add && is_text(&left, &right) {
                return self.join(&[left, right]);
            }
            let shifts = matches!(op, Op::Left | Op::Right | Op::Unsigned);
            if shifts && left.is_null() {
                return Err(nothing_on("args[0]"));
            }
            return Err(if matches!(op, Op::BitAnd | Op::Xor | Op::BitOr) {
                not_whole(&left)
            } else {
                nothing_on(if left.is_null() { "left" } else { "right" })
            });
        }
        if op == Op::Add && is_text(&left, &right) {
            return self.join(&[left, right]);
        }
        let shifts = matches!(op, Op::Left | Op::Right | Op::Unsigned);
        let bits = matches!(op, Op::BitAnd | Op::Xor | Op::BitOr);
        if shifts && let Value::Bool(_) | Value::Object(_) | Value::Text(_) = &right {
            return Err(cannot_shift(&right));
        }
        if (shifts || bits)
            && let Some(no_number) = [&left, &right].into_iter().find(|of| is_object(of))
        {
            // What stands left is turned into a whole number first.
            let is_left = matches!(left, Value::Bool(_)) || left.num() >= Some(Num::Float);
            return Err(no_whole(if is_left { &left } else { no_number }));
        }
        let has_big = left.big().or(right.big()).is_some();
        let refused = has_big.then(|| cannot_apply(op, &left, &right));
        let (left, right) = if shifts || bits {
            (left, right)
        } else {
            (shrunk(&left, &right), shrunk(&right, &left))
        };
        if bits && let (Value::Bool(_), Value::Bool(_)) = (&left, &right) {
            return known(op, &left, &right);
        }
        let (Some(one), Some(two)) = (left.num(), right.num()) else {
            return Err(refused.unwrap_or_else(|| cannot_apply(op, &left, &right)));
        };
        if shifts && two >= Num::Float {
            return Err(no_shift(two));
        }
        let has_fraction = one >= Num::Float || two >= Num::Float;
        if (shifts || bits) && has_fraction {
            let sign = op.names().0;
            // OpenSearch names a `float` for both kinds of fractions when it has no bits to work on.
            let name = if bits { Num::Float } else { one }.names().0;
            return Err(cast_fault(format!(
                "Cannot apply [{sign}] operation to type [{name}]"
            )));
        }
        let wide = if shifts { one } else { one.max(two) }.max(Num::Int);
        let right = if shifts { right } else { right.number_as(wide) };
        known(op, &left.number_as(wide), &right)
    }

    /// The text of `parts`, one after the other.
    pub(super) fn join(&mut self, parts: &[Value]) -> Result<Value, Fault> {
        let mut text = String::new();
        for part in parts {
            let part = show(part);
            self.grow(part.len())?;
            text.push_str(&part);
        }
        Ok(Value::text(text))
    }
}

/// `of`, if it is a `BigInteger` or a count of OpenSearch's, as what calculating with `other` makes of it: a `long`
/// beside a `long`, a fraction beside one, else an `int`.
fn shrunk(of: &Value, other: &Value) -> Value {
    if of.count().is_some() {
        return of.number_as(other.num().unwrap_or(Num::Int).max(Num::Int));
    }
    let big = match of {
        Value::Object(object) => match &**object {
            Object::Big(big) => big,
            _ => return of.clone(),
        },
        _ => return of.clone(),
    };
    let lowest = big
        .iter_u64_digits()
        .next()
        .unwrap_or_default()
        .cast_signed();
    let long = if big.is_negative() {
        lowest.wrapping_neg()
    } else {
        lowest
    };
    match other.num() {
        Some(Num::Double) => Value::Double(big.to_f64().unwrap_or(f64::INFINITY)),
        Some(Num::Float) => Value::Float(big.to_f32().unwrap_or(f32::INFINITY)),
        Some(Num::Long) => Value::Long(long),
        _ => Value::Int(long.as_()),
    }
}

fn is_text(left: &Value, right: &Value) -> bool {
    matches!(left, Value::Text(_)) || matches!(right, Value::Text(_))
}

/// Whether `of` is an object that is no boxed number and no count.
fn is_object(of: &Value) -> bool {
    matches!(of, Value::Text(_) | Value::Object(_)) && of.num().is_none() && of.count().is_none()
}

/// The refusal of `left` and nothing as the sides of `&`, `|` or `^`.
fn not_whole(left: &Value) -> Fault {
    if left.is_null() || left.num().is_some_and(|num| num < Num::Float) {
        return nothing_on("o");
    }
    no_whole(left)
}

fn no_whole(of: &Value) -> Fault {
    let class = class_of(of);
    cast_fault(format!("Cannot convert [{class}] to an integral value."))
}

/// The refusal of what is no number as what another is shifted by.
fn cannot_shift(by: &Value) -> Fault {
    let class = class_of(by);
    if matches!(by, Value::Bool(_)) || by.big().is_some() {
        return cast_fault(format!("Cannot cast {class} to java.lang.Long"));
    }
    no_number(by)
}

/// Java's own refusal of an object where it needs a number.
pub(super) fn no_number(of: &Value) -> Fault {
    let (class, number) = (class_of(of), "java.lang.Number");
    cast_fault(format!(
        "class {class} cannot be cast to class {number} ({class} and {number} are in module java.base of loader 'bootstrap')"
    ))
}

/// The refusal of a number with a fraction as what another is shifted by.
fn no_shift(by: Num) -> Fault {
    let class = by.names().1;
    cast_fault(format!("Cannot cast {class} to java.lang.Long"))
}

fn cannot_apply(op: Op, left: &Value, right: &Value) -> Fault {
    let (sign, one, two) = (op.names().0, class_of(left), class_of(right));
    let shifts = matches!(op, Op::Left | Op::Right | Op::Unsigned);
    if let (Value::Bool(_), right) = (left, right)
        && (shifts || matches!(right, Value::Bool(_)))
    {
        return cast_fault(format!("Cannot apply [{sign}] operation to type [boolean]"));
    }
    // Java looks for the calculation by the kind of number, and only then sees that a truth is none.
    if let (Value::Bool(_), Some(num)) = match (left, right) {
        (Value::Bool(_), _) => (left, right.num()),
        _ => (right, left.num()),
    } {
        let to = num.max(Num::Int).names().1;
        return cast_fault(format!("Cannot cast java.lang.Boolean to {to}"));
    }
    // OpenSearch names the wrong one of these.
    let sign = if op == Op::AtLeast { ">" } else { sign };
    cast_fault(format!(
        "Cannot apply [{sign}] operation to types [{one}] and [{two}]."
    ))
}

/// A calculation with two values of one type, or a shift.
pub(crate) fn known(op: Op, left: &Value, right: &Value) -> Result<Value, Fault> {
    Ok(match (left, right) {
        (Value::Bool(one), Value::Bool(two)) => Value::Bool(match op {
            Op::BitAnd => one & two,
            Op::BitOr => one | two,
            _ => one ^ two,
        }),
        (Value::Int(one), _) if matches!(op, Op::Left | Op::Right | Op::Unsigned) => {
            let by = shift(right, 31)?;
            Value::Int(match op {
                Op::Left => one.wrapping_shl(by),
                Op::Right => one.wrapping_shr(by),
                _ => one.cast_unsigned().wrapping_shr(by).cast_signed(),
            })
        }
        (Value::Long(one), _) if matches!(op, Op::Left | Op::Right | Op::Unsigned) => {
            let by = shift(right, 63)?;
            Value::Long(match op {
                Op::Left => one.wrapping_shl(by),
                Op::Right => one.wrapping_shr(by),
                _ => one.cast_unsigned().wrapping_shr(by).cast_signed(),
            })
        }
        (Value::Int(one), Value::Int(two)) => Value::Int(match op {
            Op::Add => one.wrapping_add(*two),
            Op::Sub => one.wrapping_sub(*two),
            Op::Mul => one.wrapping_mul(*two),
            Op::Div if *two != 0 => one.wrapping_div(*two),
            Op::Rem if *two != 0 => one.wrapping_rem(*two),
            Op::BitAnd => one & two,
            Op::Xor => one ^ two,
            Op::BitOr => one | two,
            _ => return Err(by_zero()),
        }),
        (Value::Long(one), Value::Long(two)) => Value::Long(match op {
            Op::Add => one.wrapping_add(*two),
            Op::Sub => one.wrapping_sub(*two),
            Op::Mul => one.wrapping_mul(*two),
            Op::Div if *two != 0 => one.wrapping_div(*two),
            Op::Rem if *two != 0 => one.wrapping_rem(*two),
            Op::BitAnd => one & two,
            Op::Xor => one ^ two,
            Op::BitOr => one | two,
            _ => return Err(by_zero()),
        }),
        (Value::Float(one), Value::Float(two)) => Value::Float(match op {
            Op::Add => one + two,
            Op::Sub => one - two,
            Op::Mul => one * two,
            Op::Div => one / two,
            _ => one % two,
        }),
        (Value::Double(one), Value::Double(two)) => Value::Double(match op {
            Op::Add => one + two,
            Op::Sub => one - two,
            Op::Mul => one * two,
            Op::Div => one / two,
            _ => one % two,
        }),
        _ if left.is_null() || right.is_null() => return Err(null()),
        _ => return Err(cannot_apply(op, left, right)),
    })
}

fn by_zero() -> Fault {
    thrown("ArithmeticException", "/ by zero")
}

/// How far to shift: the last bits of the number, as Java takes them.
fn shift(by: &Value, bits: i64) -> Result<u32, Fault> {
    if let Some(num) = by.num().filter(|num| *num >= Num::Float) {
        return Err(no_shift(num));
    }
    if by.is_null() {
        return Err(null());
    }
    let long = by.as_long().filter(|_| by.big().is_none());
    let by = long.ok_or_else(|| cannot_shift(by))?;
    Ok((by & bits).as_())
}

/// `left op right` for the comparisons, done in `of`.
pub(super) fn compare(op: Op, of: &Type, left: &Value, right: &Value) -> Result<bool, Fault> {
    let is_number = |of: &Value| of.num().is_some() || of.count().is_some() || of.big().is_some();
    let is_simple = left.num().is_some() && right.num().is_some();
    let are_numbers = !is_simple && is_number(left) && is_number(right);
    if (are_numbers || left.count().or(right.count()).is_some())
        && !matches!(op, Op::Same | Op::NotSame)
    {
        let (one, two) = (shrunk(left, right), shrunk(right, left));
        return compare(op, of, &one, &two);
    }
    Ok(match op {
        Op::Same => same(left, right),
        Op::NotSame => !same(left, right),
        Op::Equal => is_equal(of, left, right),
        Op::NotEqual => !is_equal(of, left, right),
        _ => {
            if left.is_null() || right.is_null() {
                return Err(nothing_on(if left.is_null() { "left" } else { "right" }));
            }
            let (Some(_), Some(_)) = (left.num(), right.num()) else {
                return Err(cannot_apply(op, left, right));
            };
            let order = numbers(left, right);
            match op {
                Op::Less => order == Some(Ordering::Less),
                Op::AtMost => matches!(order, Some(Ordering::Less | Ordering::Equal)),
                Op::Greater => order == Some(Ordering::Greater),
                _ => matches!(order, Some(Ordering::Greater | Ordering::Equal)),
            }
        }
    })
}

/// `==`, which compares numbers of any types when these are not known before.
fn is_equal(of: &Type, left: &Value, right: &Value) -> bool {
    let is_number = left.num().is_some() && right.num().is_some();
    if is_number && matches!(of, Type::Def | Type::Num(_)) {
        return numbers(left, right) == Some(Ordering::Equal);
    }
    equal(left, right)
}

/// The order of two numbers in the wider of their types; none with a value that is no number.
fn numbers(left: &Value, right: &Value) -> Option<Ordering> {
    match left.num()?.max(right.num()?) {
        Num::Double => left.as_double()?.partial_cmp(&right.as_double()?),
        Num::Float => left.as_float()?.partial_cmp(&right.as_float()?),
        _ => Some(left.as_long()?.cmp(&right.as_long()?)),
    }
}
