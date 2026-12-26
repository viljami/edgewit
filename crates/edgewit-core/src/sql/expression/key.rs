//! What the rows of two tables are matched by (ADR 0331): the two sides of an `=`, each as a value to look the other up
//! with.

use serde_json::Value;

use super::{
    bind::{Bound, Node},
    eval::Context,
    value::Val,
};
use crate::sql::{SqlError, parser::Op};

/// A value that equals another where the two are the same: a whole number whatever the type of its field.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Key {
    Whole(i64),
    /// A fraction, by its bits.
    Real(u64),
    Text(String),
}

impl Key {
    /// `value` as a key, `None` for `NULL`, which equals nothing.
    pub(super) fn of(value: Val) -> Option<Self> {
        Some(match value {
            Val::Null => return None,
            Val::Whole(whole) => Self::Whole(whole),
            Val::Real(real) => {
                let whole = num_traits::AsPrimitive::<i64>::as_(real);
                let is_whole =
                    num_traits::AsPrimitive::<f64>::as_(whole).to_bits() == real.to_bits();
                if is_whole || real == 0.0 {
                    Self::Whole(whole)
                } else {
                    Self::Real(real.to_bits())
                }
            }
            other => Self::Text(other.text()),
        })
    }

    /// About how many bytes the key keeps.
    #[must_use]
    pub fn size(&self) -> usize {
        size_of::<Self>()
            + match self {
                Self::Text(text) => text.len(),
                Self::Whole(_) | Self::Real(_) => 0,
            }
    }
}

impl Bound {
    /// The two sides of an `=`, as values of one type; `None` for anything else.
    #[must_use]
    pub fn sides(self) -> Option<(Self, Self)> {
        match self.node {
            Node::Compare(Op::Eq, left, right) => Some((*left, *right)),
            _ => None,
        }
    }

    /// The value on the row that `field` reads as a key, `None` for `NULL`, which equals nothing.
    ///
    /// # Errors
    ///
    /// Those of [`Bound::evaluate`].
    pub fn key(
        &self,
        context: &Context,
        field: &dyn Fn(&str) -> Value,
    ) -> Result<Option<Key>, SqlError> {
        let value = self
            .value(context, field)
            .map_err(|bad| bad.error(context.dialect))?;
        Ok(Key::of(value))
    }
}

#[cfg(test)]
mod tests;
