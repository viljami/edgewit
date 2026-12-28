//! Which rows of two tables meet (ADR 0409): by the values on the two sides of the `=`s of a condition, then by the rest of
//! it, computed on each pair.

use std::collections::HashMap;

use serde_json::{Map, Value};

use super::Table;
use crate::sql::{
    SqlError,
    expression::{Bound, Context, Dialect, Expr, Join, Key, bind},
    filter::parts,
    memory,
    parser::Op,
    rows::check_condition,
};

/// How many pairs are looked at between two looks at whether somebody still waits.
const PACE: usize = 4096;

/// What stands before the name of a field of the rows so far, and of one of the search beside them, in a condition.
pub const LEFT: char = '<';
pub const RIGHT: char = '>';

type Row = Map<String, Value>;

/// A condition on two rows, its fields named with their side before them.
pub struct Meeting {
    context: Context,
    /// The two sides of each `=`: that of the rows so far, and that of the search.
    keys: Vec<(Bound, Bound)>,
    rest: Vec<Bound>,
    /// Whether it is enough to know that a row meets one.
    is_any: bool,
}

/// The value of `name`, with its side before it, in a pair of rows.
fn read(pair: (Option<&Row>, Option<&Row>), name: &str) -> Value {
    let (row, name) = match name.strip_prefix(LEFT) {
        Some(name) => (pair.0, name),
        None => (pair.1, name.strip_prefix(RIGHT).unwrap_or(name)),
    };
    row.and_then(|row| row.get(name))
        .cloned()
        .unwrap_or_default()
}

/// Whether `expr` reads fields, and only of `side`.
fn is_of(expr: &Expr, side: char) -> bool {
    let mut names = Vec::new();
    expr.fields(&mut names);
    !names.is_empty() && names.iter().all(|name| name.starts_with(side))
}

impl Meeting {
    /// `condition` on rows of `left` and `right`; without one every row meets every other.
    ///
    /// # Errors
    ///
    /// An operator or a function given what it does not take, and what is no condition.
    pub fn new(condition: Option<&Expr>, left: &Table, right: &Table) -> Result<Self, SqlError> {
        let mut meeting = Self {
            context: Context::new(Dialect::Ppl),
            keys: Vec::new(),
            rest: Vec::new(),
            is_any: false,
        };
        let kind = |name: &str| {
            let found = match name.strip_prefix(LEFT) {
                Some(name) => left.field(name),
                None => right.field(name.trim_start_matches(RIGHT)),
            };
            found.map(|field| field.kind)
        };
        for part in condition.into_iter().flat_map(|all| parts(all, Join::And)) {
            let bound = bind(part, Dialect::Ppl, &kind)?;
            check_condition(part, &bound)?;
            if let Expr::Compare(Op::Eq, one, other) = part {
                let swapped = is_of(one, RIGHT) && is_of(other, LEFT);
                if swapped || is_of(one, LEFT) && is_of(other, RIGHT) {
                    let sides =
                        bound.sides().map(
                            |(one, other)| {
                                if swapped { (other, one) } else { (one, other) }
                            },
                        );
                    meeting.keys.extend(sides);
                    continue;
                }
            }
            meeting.rest.push(bound);
        }
        Ok(meeting)
    }

    /// The values that a row has on its side of each `=`; `None` where one is missing, which equals nothing.
    fn key(
        &self,
        pair: (Option<&Row>, Option<&Row>),
        side: impl Fn(&(Bound, Bound)) -> &Bound,
    ) -> Result<Option<Vec<Key>>, SqlError> {
        let mut values = Vec::with_capacity(self.keys.len());
        for key in &self.keys {
            match side(key).key(&self.context, &|name| read(pair, name))? {
                Some(value) => values.push(value),
                None => return Ok(None),
            }
        }
        Ok(Some(values))
    }

    /// The same, for who asks only whether a row meets one: of several it finds the first.
    pub fn any(self) -> Self {
        Self {
            is_any: true,
            ..self
        }
    }

    /// Whether a row meets all rows with its values on the sides of the `=`s, so that two rows meet the same or none in
    /// common.
    pub fn is_by_values(&self) -> bool {
        self.rest.is_empty()
    }

    /// Hands `take` each row of `left` with the places in `right` of those that it meets, `None` for a row without a value
    /// to match by.
    ///
    /// # Errors
    ///
    /// A value that cannot be computed, those of `take`, and a query that nobody waits for any more.
    pub fn each(
        &self,
        left: Vec<Row>,
        right: &[Row],
        mut take: impl FnMut(Row, Option<&[usize]>) -> Result<(), SqlError>,
    ) -> Result<(), SqlError> {
        let mut places: HashMap<Vec<Key>, Vec<usize>> = HashMap::new();
        for (at, row) in right.iter().enumerate() {
            if let Some(key) = self.key((None, Some(row)), |(_, right)| right)? {
                places.entry(key).or_default().push(at);
            }
        }
        let mut seen = 0_usize;
        let mut met = Vec::new();
        for row in left {
            met.clear();
            let key = self.key((Some(&row), None), |(left, _)| left)?;
            let found = key.as_ref().and_then(|key| places.get(key));
            if self.is_by_values() {
                let found = found.map_or(&[][..], Vec::as_slice);
                take(row, key.is_some().then_some(found))?;
                continue;
            }
            for at in found.into_iter().flatten() {
                seen += 1;
                if seen.is_multiple_of(PACE) {
                    memory::check(Dialect::Ppl)?;
                }
                let field = |name: &str| read((Some(&row), Some(&right[*at])), name);
                let mut is_met = true;
                for part in &self.rest {
                    is_met = is_met && part.is_met(&self.context, &field)?;
                }
                if is_met {
                    met.push(*at);
                    if self.is_any {
                        break;
                    }
                }
            }
            take(row, key.is_some().then_some(&met))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
