//! Numbers from one type to another, as Java's casts do it.

use num_bigint::{BigInt, Sign};
use num_traits::{AsPrimitive, ToPrimitive};

use super::{Object, Value};
use crate::types::Num;

impl Value {
    /// The number as one of `num`. What is no number stays as it is.
    #[must_use]
    pub fn number_as(&self, num: Num) -> Self {
        match num {
            // A fraction is cut to an `int` with its own limits, not through a `long`, also for what is narrower.
            Num::Byte => self.as_int().map(|of| Self::Byte(of.as_())),
            Num::Short => self.as_int().map(|of| Self::Short(of.as_())),
            Num::Char => self.as_int().map(|of| Self::Char(of.as_())),
            Num::Int => self.as_int().map(Self::Int),
            Num::Long => self.as_long().map(Self::Long),
            Num::Float => self.as_float().map(Self::Float),
            Num::Double => self.as_double().map(Self::Double),
        }
        .unwrap_or_else(|| self.clone())
    }

    /// The count that OpenSearch hands to a script in a class of its own.
    pub(crate) fn count(&self) -> Option<i64> {
        match self {
            Self::Object(object) => match &**object {
                Object::Count(count) => Some(*count),
                _ => None,
            },
            _ => None,
        }
    }

    pub(crate) fn big(&self) -> Option<&BigInt> {
        match self {
            Self::Object(object) => match &**object {
                Object::Big(number) => Some(number),
                _ => None,
            },
            _ => None,
        }
    }

    #[must_use]
    pub fn as_int(&self) -> Option<i32> {
        match self {
            Self::Float(of) => Some(of.as_()),
            Self::Double(of) => Some(of.as_()),
            _ => self.as_long().map(int),
        }
    }

    #[must_use]
    pub fn as_long(&self) -> Option<i64> {
        Some(match self {
            Self::Byte(of) => i64::from(*of),
            Self::Short(of) => i64::from(*of),
            Self::Char(of) => i64::from(*of),
            Self::Int(of) => i64::from(*of),
            Self::Long(of) => *of,
            Self::Float(of) => of.as_(),
            Self::Double(of) => of.as_(),
            _ => self.count().or_else(|| self.big().map(low))?,
        })
    }

    #[must_use]
    pub fn as_float(&self) -> Option<f32> {
        Some(match self {
            Self::Float(of) => *of,
            Self::Double(of) => of.as_(),
            Self::Object(_) if self.count().is_none() => self.big()?.to_f32()?,
            _ => self.as_long()?.as_(),
        })
    }

    #[must_use]
    pub fn as_double(&self) -> Option<f64> {
        Some(match self {
            Self::Float(of) => f64::from(*of),
            Self::Double(of) => *of,
            Self::Object(_) if self.count().is_none() => self.big()?.to_f64()?,
            _ => self.as_long()?.as_(),
        })
    }
}

/// The low 64 bits, as Java's `longValue` gives them.
fn low(of: &BigInt) -> i64 {
    let low = of.iter_u64_digits().next().unwrap_or(0).cast_signed();
    if of.sign() == Sign::Minus {
        low.wrapping_neg()
    } else {
        low
    }
}

/// The lower half of a `long`.
fn int(of: i64) -> i32 {
    of.as_()
}
