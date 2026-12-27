//! The expressions of a statement: conditions, columns and what rows are grouped and ordered by.

use super::{Parser, is_reserved};
use crate::sql::{
    SqlError,
    expression::{self, Dialect, Expr},
};

impl Parser<'_> {
    /// An expression, a condition or an aggregate.
    pub(super) fn condition(&mut self) -> Result<Expr, SqlError> {
        let mut at = self.at;
        let expr = expression::parse(&self.tokens, &mut at, Dialect::Sql, is_reserved)
            .map_err(|bad| self.unexpected_at(bad))?;
        self.at = at;
        Ok(expr)
    }
}
