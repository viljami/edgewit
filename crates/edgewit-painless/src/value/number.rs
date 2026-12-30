//! Numbers from one type to another, as Java's casts do it.

use num_traits::AsPrimitive;

use super::Value;
use crate::types::Num;

impl Value {
    /// The number as one of `num`. What is no number stays as it is.
    #[must_use]
    pub fn number_as(&self, num: Num) -> Self {
        match num {
            Num::Byte => self.as_long().map(|of| Self::Byte(int(of).as_())),
            Num::Short => self.as_long().map(|of| Self::Short(int(of).as_())),
            Num::Char => self.as_long().map(|of| Self::Char(int(of).as_())),
            // A fraction is cut to an `int` with its own limits, not through a `long`.
            Num::Int => self.as_int().map(Self::Int),
            Num::Long => self.as_long().map(Self::Long),
            Num::Float => self.as_float().map(Self::Float),
            Num::Double => self.as_double().map(Self::Double),
        }
        .unwrap_or_else(|| self.clone())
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
            _ => return None,
        })
    }

    #[must_use]
    pub fn as_float(&self) -> Option<f32> {
        Some(match self {
            Self::Float(of) => *of,
            Self::Double(of) => of.as_(),
            _ => self.as_long()?.as_(),
        })
    }

    #[must_use]
    pub fn as_double(&self) -> Option<f64> {
        Some(match self {
            Self::Float(of) => f64::from(*of),
            Self::Double(of) => *of,
            _ => self.as_long()?.as_(),
        })
    }
}

/// The lower half of a `long`.
fn int(of: i64) -> i32 {
    of.as_()
}
