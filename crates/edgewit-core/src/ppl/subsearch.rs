//! The searches in brackets of an expression (ADR 0447): `k in [source=b | fields k]`, `exists [source=b]`, and one that
//! answers a value. One that names no field of the rows around it is answered once and stands there as a constant.

use serde_json::Value;

use super::{illegal, parser::Query, refused};
use crate::sql::{
    SqlError,
    expression::Expr,
    limits,
    rows::Column,
    subquery::{MOST, typed},
};

/// A search, and what the expression asks of its rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Subsearch {
    pub ask: Ask,
    pub query: Query,
}

// The numbers of a query are finite.
impl Eq for Subsearch {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// `[...]`: the one value of its only row.
    Value,
    /// `exists [...]`: whether it has a row.
    Exists,
    /// `a in [...]` and `(a, b) in [...]`: whether these are the values of one of its rows.
    In(Vec<Expr>),
}

impl Subsearch {
    /// What is looked for among the rows.
    #[must_use]
    pub fn values(&self) -> &[Expr] {
        match &self.ask {
            Ask::In(values) => values,
            Ask::Value | Ask::Exists => &[],
        }
    }

    /// The search with what `each` makes of the values that are looked for.
    pub(crate) fn with(&self, each: &dyn Fn(&Expr) -> Expr) -> Self {
        let ask = match &self.ask {
            Ask::In(values) => Ask::In(values.iter().map(each).collect()),
            other => other.clone(),
        };
        let query = self.query.clone();
        Self { ask, query }
    }

    /// How many rows tell the answer, `None` for all.
    #[must_use]
    pub fn most(&self) -> Option<u64> {
        match self.ask {
            Ask::Exists => Some(1),
            // A second row is a mistake.
            Ask::Value => Some(2),
            Ask::In(_) => limits::node().listed_rows,
        }
    }

    /// Checks that `columns`, those of the search, are as many as are asked for.
    ///
    /// # Errors
    ///
    /// More or fewer of them.
    pub fn check(&self, columns: &[Column]) -> Result<(), SqlError> {
        match &self.ask {
            Ask::In(values) if values.len() != columns.len() => Err(refused(
                "SemanticCheckException",
                "The number of columns in the left hand side of an IN subquery does not match the number of columns in the output of subquery",
            )),
            Ask::Value if columns.len() != 1 => Err(illegal(format!(
                "A search in brackets that stands for a value must have one column, but has {}",
                columns.len()
            ))),
            _ => Ok(()),
        }
    }

    /// The constant that stands for the search with `rows` of `columns`; `None` where none can: the rows are looked up.
    ///
    /// # Errors
    ///
    /// Other columns than asked for, and several rows where one value is.
    pub fn constant(
        &self,
        columns: &[Column],
        rows: Vec<Vec<Value>>,
    ) -> Result<Option<Expr>, SqlError> {
        self.check(columns)?;
        let is_plain = |value: &Value| !value.is_array() && !value.is_object();
        Ok(match (&self.ask, columns) {
            (Ask::Exists, _) => Some(Expr::Literal((!rows.is_empty()).into())),
            (Ask::Value, [column]) => {
                let value = only(rows.into_iter().flatten())?;
                // A null alone has no type.
                let is_typed = is_plain(&value) && !value.is_null();
                is_typed.then(|| typed(value, &column.kind))
            }
            (Ask::In(values), [_]) => {
                let mut found: Vec<Value> = rows.into_iter().flatten().collect();
                found.sort_by_cached_key(Value::to_string);
                found.dedup();
                let is_listed = found.len() <= MOST && found.iter().all(is_plain);
                is_listed.then(|| {
                    let list = found.into_iter().map(Expr::Literal).collect();
                    Expr::In(Box::new(values[0].clone()), list)
                })
            }
            _ => None,
        })
    }
}

/// The only one of `values`, null where there is none.
///
/// # Errors
///
/// A second one.
pub fn only(mut values: impl Iterator<Item = Value>) -> Result<Value, SqlError> {
    let value = values.next().unwrap_or_default();
    match values.next() {
        None => Ok(value),
        Some(_) => Err(illegal(
            "A search in brackets that stands for a value must have at most one row",
        )),
    }
}

#[cfg(test)]
mod tests;
