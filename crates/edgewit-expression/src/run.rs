//! Runs an expression.

use num_traits::AsPrimitive;

use crate::{Metres, lexer::Kind};

#[derive(Debug)]
pub enum Code {
    Double(f64),
    /// A number written in base 8 or 16.
    Whole(i64),
    /// The place of a variable.
    Variable(usize),
    One(fn(f64) -> f64, Box<[Code]>),
    Two(fn(f64, f64) -> f64, Box<[Code]>),
    /// The metres between two places, times a number.
    Distance(Metres, f64, Box<[Code]>),
    Not(Box<Code>),
    Flip(Box<Code>),
    Minus(Box<Code>),
    Both(Kind, Box<[Code; 2]>),
    Choice(Box<[Code; 3]>),
}

/// What a part gives. What is around it says as what it takes it, with the casts of Java.
#[derive(Debug, Clone, Copy)]
pub enum Value {
    Double(f64),
    Long(i64),
}

impl Value {
    pub fn double(self) -> f64 {
        match self {
            Self::Double(of) => of,
            Self::Long(of) => of.as_(),
        }
    }

    fn long(self) -> i64 {
        match self {
            Self::Double(of) => of.as_(),
            Self::Long(of) => of,
        }
    }

    fn int(self) -> i32 {
        match self {
            Self::Double(of) => of.as_(),
            Self::Long(of) => of.as_(),
        }
    }

    fn holds(self) -> bool {
        self.int() != 0
    }
}

fn truth(of: bool) -> Value {
    Value::Long(of.into())
}

impl Code {
    pub fn value<E>(&self, variable: &dyn Fn(usize) -> Result<f64, E>) -> Result<Value, E> {
        let double = |code: &Self| code.value(variable).map(Value::double);
        Ok(match self {
            Self::Double(of) => Value::Double(*of),
            Self::Whole(of) => Value::Long(*of),
            Self::Variable(at) => Value::Double(variable(*at)?),
            Self::One(call, of) => Value::Double(call(double(&of[0])?)),
            Self::Two(call, of) => Value::Double(call(double(&of[0])?, double(&of[1])?)),
            Self::Distance(metres, times, of) => {
                let from = (double(&of[0])?, double(&of[1])?);
                let to = (double(&of[2])?, double(&of[3])?);
                Value::Double(metres(from, to) * times)
            }
            Self::Not(of) => truth(!of.value(variable)?.holds()),
            Self::Flip(of) => Value::Long(!of.value(variable)?.long()),
            Self::Minus(of) => Value::Double(-double(of)?),
            Self::Both(Kind::And, of) => {
                let [a, b] = &**of;
                truth(a.value(variable)?.holds() && b.value(variable)?.holds())
            }
            Self::Both(Kind::Or, of) => {
                let [a, b] = &**of;
                truth(a.value(variable)?.holds() || b.value(variable)?.holds())
            }
            Self::Both(kind, of) => {
                let [a, b] = &**of;
                both(*kind, a.value(variable)?, b.value(variable)?)
            }
            Self::Choice(of) => {
                let [when, then, other] = &**of;
                let is_so = when.value(variable)?.holds();
                if is_so { then } else { other }.value(variable)?
            }
        })
    }
}

fn both(kind: Kind, a: Value, b: Value) -> Value {
    let (x, y) = (a.double(), b.double());
    let shift = b.int().cast_unsigned();
    match kind {
        Kind::Times => Value::Double(x * y),
        Kind::Over => Value::Double(x / y),
        Kind::Rest => Value::Double(x % y),
        Kind::Plus => Value::Double(x + y),
        Kind::Minus => Value::Double(x - y),
        Kind::Left => Value::Long(a.long().wrapping_shl(shift)),
        Kind::Right => Value::Long(a.long().wrapping_shr(shift)),
        Kind::RightZeros => {
            let bits = a.long().cast_unsigned().wrapping_shr(shift);
            Value::Long(bits.cast_signed())
        }
        Kind::Less => truth(x < y),
        Kind::AtMost => truth(x <= y),
        Kind::More => truth(x > y),
        Kind::AtLeast => truth(x >= y),
        Kind::BitAnd => Value::Long(a.long() & b.long()),
        Kind::BitXor => Value::Long(a.long() ^ b.long()),
        Kind::BitOr => Value::Long(a.long() | b.long()),
        kind => {
            let is_same = x.partial_cmp(&y).is_some_and(std::cmp::Ordering::is_eq);
            truth(is_same == (kind == Kind::Same))
        }
    }
}
