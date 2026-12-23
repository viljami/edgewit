//! The value of an expression on a row: `null` in, `null` out; whole numbers stay whole, and a division by zero is
//! `null`.

use std::cmp::Ordering;

use serde_json::{Number, Value};

use super::{Arith, Dialect, Expr};
use crate::{
    mapping::FieldType,
    sql::{grouped, parser::Op},
};

/// The value of `expr` in `dialect` on the row `field` reads, as a value of `kind` (the type
/// [`super::kind()`] gives it).
#[must_use]
pub fn evaluate(
    expr: &Expr,
    kind: &FieldType,
    dialect: Dialect,
    field: &dyn Fn(&str) -> Value,
) -> Value {
    let value = Evaluator { dialect, field }.value(expr);
    cast(kind, value)
}

#[derive(Debug, Clone, Copy)]
enum Num {
    Whole(i64),
    Real(f64),
}

impl Num {
    fn of(value: &Value) -> Option<Self> {
        let Value::Number(number) = value else {
            return None;
        };
        number
            .as_i64()
            .map(Self::Whole)
            .or_else(|| number.as_f64().map(Self::Real))
    }

    fn real(self) -> f64 {
        match self {
            Self::Whole(whole) => Number::from(whole).as_f64().unwrap_or_default(),
            Self::Real(real) => real,
        }
    }

    fn value(self) -> Value {
        match self {
            Self::Whole(whole) => whole.into(),
            Self::Real(real) => Number::from_f64(real).map_or(Value::Null, Value::Number),
        }
    }
}

struct Evaluator<'a> {
    dialect: Dialect,
    field: &'a dyn Fn(&str) -> Value,
}

impl Evaluator<'_> {
    fn value(&self, expr: &Expr) -> Value {
        match expr {
            Expr::Field(name) => (self.field)(name),
            Expr::Literal(value) => value.clone(),
            Expr::Negate(inner) => match Num::of(&self.value(inner)) {
                Some(Num::Whole(whole)) => whole.wrapping_neg().into(),
                Some(Num::Real(real)) => Num::Real(-real).value(),
                None => Value::Null,
            },
            Expr::Arith(op, left, right) => {
                arith(*op, false, &self.value(left), &self.value(right))
            }
            Expr::Compare(op, left, right) => grouped::compare(
                &self.value(left),
                &self.value(right),
            )
            .map_or(Value::Null, |ordering| {
                Value::Bool(match op {
                    Op::Eq => ordering == Ordering::Equal,
                    Op::Ne => ordering != Ordering::Equal,
                    Op::Lt => ordering == Ordering::Less,
                    Op::Le => ordering != Ordering::Greater,
                    Op::Gt => ordering == Ordering::Greater,
                    Op::Ge => ordering != Ordering::Less,
                })
            }),
            Expr::Call(name, args) => self.call(name, args),
        }
    }

    /// The value of argument `index`, `null` where there is none.
    fn arg(&self, args: &[Expr], index: usize) -> Value {
        args.get(index).map_or(Value::Null, |arg| self.value(arg))
    }

    fn call(&self, name: &str, args: &[Expr]) -> Value {
        match name {
            "if" => {
                let chosen = if self.arg(args, 0) == Value::Bool(true) {
                    1
                } else {
                    2
                };
                return self.arg(args, chosen);
            }
            "ifnull" => {
                let first = self.arg(args, 0);
                return if first.is_null() {
                    self.arg(args, 1)
                } else {
                    first
                };
            }
            "isnull" => return self.arg(args, 0).is_null().into(),
            "isnotnull" => return (!self.arg(args, 0).is_null()).into(),
            _ => {}
        }
        let values: Vec<Value> = args.iter().map(|arg| self.value(arg)).collect();
        if values.iter().any(Value::is_null) {
            return Value::Null;
        }
        match name {
            "concat" => values
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .map_or_else(|| value.to_string(), str::to_owned)
                })
                .collect::<String>()
                .into(),
            "mod" => arith(
                Arith::Rem,
                self.dialect == Dialect::Sql,
                values.first().unwrap_or(&Value::Null),
                values.get(1).unwrap_or(&Value::Null),
            ),
            _ => {
                let rest = values.get(1..).unwrap_or_default();
                match values.first().map(|first| (first.as_str(), Num::of(first))) {
                    Some((Some(text), _)) => text_function(name, text, rest),
                    Some((_, Some(number))) => number_function(name, number, rest),
                    _ => Value::Null,
                }
            }
        }
    }
}

fn text_function(name: &str, text: &str, rest: &[Value]) -> Value {
    match name {
        "upper" => text.to_uppercase().into(),
        "lower" => text.to_lowercase().into(),
        "trim" => text.trim().into(),
        "ltrim" => text.trim_start().into(),
        "rtrim" => text.trim_end().into(),
        "length" => text.len().into(),
        "substring" | "substr" => substring(text, rest),
        _ => Value::Null,
    }
}

/// `substring(text, start[, length])`, from 1, or counted from the end when `start` is negative.
fn substring(text: &str, rest: &[Value]) -> Value {
    let chars: Vec<char> = text.chars().collect();
    let count = i64::try_from(chars.len()).unwrap_or(i64::MAX);
    let start = rest.first().and_then(Value::as_i64).unwrap_or_default();
    let from = match start {
        0 => return String::new().into(),
        start if start > 0 => start - 1,
        start => count + start,
    };
    let length = rest
        .get(1)
        .map_or(count, |length| length.as_i64().unwrap_or_default());
    if from < 0 || length <= 0 {
        return String::new().into();
    }
    chars
        .iter()
        .skip(usize::try_from(from).unwrap_or(usize::MAX))
        .take(usize::try_from(length).unwrap_or(usize::MAX))
        .collect::<String>()
        .into()
}

fn number_function(name: &str, number: Num, rest: &[Value]) -> Value {
    let real = number.real();
    match (name, number) {
        ("abs", Num::Whole(whole)) => whole.wrapping_abs().into(),
        ("ceil" | "ceiling" | "floor" | "round", Num::Whole(_)) if rest.is_empty() => {
            number.value()
        }
        ("ceil" | "ceiling", _) => Num::Real(real.ceil()).value(),
        ("floor", _) => Num::Real(real.floor()).value(),
        ("round", _) => {
            let digits = rest.first().and_then(Value::as_i64).unwrap_or_default();
            let scale = 10_f64.powi(i32::try_from(digits).unwrap_or_default());
            Num::Real((real * scale).round() / scale).value()
        }
        ("abs", _) => Num::Real(real.abs()).value(),
        ("sqrt", _) if real >= 0.0 => Num::Real(real.sqrt()).value(),
        ("pow" | "power", _) => {
            let exponent = rest.first().and_then(Num::of).map_or(f64::NAN, Num::real);
            Num::Real(real.powf(exponent)).value()
        }
        _ => Value::Null,
    }
}

/// `left op right`, `null` where either is no number or for a division by zero; with `floor` a remainder takes
/// the divisor's sign, as SQL's `mod` does.
fn arith(op: Arith, floor: bool, left: &Value, right: &Value) -> Value {
    let (Some(left), Some(right)) = (Num::of(left), Num::of(right)) else {
        return Value::Null;
    };
    if let (Num::Whole(left), Num::Whole(right)) = (left, right) {
        return match op {
            Arith::Add => left.wrapping_add(right).into(),
            Arith::Sub => left.wrapping_sub(right).into(),
            Arith::Mul => left.wrapping_mul(right).into(),
            _ if right == 0 => Value::Null,
            Arith::Div => left.wrapping_div(right).into(),
            Arith::Rem if floor => left
                .wrapping_rem(right)
                .wrapping_add(right)
                .wrapping_rem(right)
                .into(),
            Arith::Rem => left.wrapping_rem(right).into(),
        };
    }
    let (left, right) = (left.real(), right.real());
    let result = match op {
        Arith::Add => left + right,
        Arith::Sub => left - right,
        Arith::Mul => left * right,
        _ if right.abs() < f64::MIN_POSITIVE => return Value::Null,
        Arith::Div => left / right,
        Arith::Rem if floor => left - right * (left / right).floor(),
        Arith::Rem => left % right,
    };
    Num::Real(result).value()
}

/// `value` as a value of `kind`: whole numbers cut toward zero, real numbers with a fraction.
fn cast(kind: &FieldType, value: Value) -> Value {
    let Some(number) = Num::of(&value) else {
        return value;
    };
    match kind {
        FieldType::Long | FieldType::Integer | FieldType::Short | FieldType::Byte => match number {
            Num::Whole(_) => value,
            Num::Real(real) => real
                .trunc()
                .to_string()
                .parse::<i64>()
                .map_or(Value::Null, Value::from),
        },
        FieldType::Double | FieldType::Float | FieldType::HalfFloat | FieldType::ScaledFloat(_) => {
            Num::Real(number.real()).value()
        }
        _ => value,
    }
}
