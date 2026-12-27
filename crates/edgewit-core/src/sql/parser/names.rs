//! What a statement's names stand for: a field written with its index's name or alias (`e.k`), a column by its alias or
//! its number in `GROUP BY` and `ORDER BY`.

use serde_json::Value;

use super::{Column, Columns, Order, Parser, Token};
use crate::sql::{SqlError, expression::Expr};

/// Leaves the `prefixes`, the name and the alias of the one index in the `FROM` at `from`, out of the names in `tokens`:
/// `SELECT e.k FROM ex e` asks for `k`.
pub(super) fn unqualify(tokens: &mut [(Token, usize)], from: usize, prefixes: &[String]) {
    for (at, (token, _)) in tokens.iter_mut().enumerate() {
        if let Token::Name(name) | Token::Quoted(name) = token
            && at != from + 1
            && let Some(field) = prefixes
                .iter()
                .find_map(|prefix| name.strip_prefix(prefix.as_str()))
            && !field.is_empty()
        {
            if field == "*" {
                *token = Token::Symbol("*");
            } else {
                *name = field.to_owned();
            }
        }
    }
}

/// `expr` with what each alias of `columns` stands for in its place.
pub(super) fn unaliased(expr: &Expr, columns: &Columns) -> Expr {
    expr.replaced(&|part| match part {
        Expr::Field(_) => column(columns, part).map(|column| column.item.expr()),
        // An aggregate is of the fields of the rows.
        Expr::Aggregate(_) => Some(part.clone()),
        _ => None,
    })
}

/// The column that a name, its alias, or a number, its place from 1, stands for.
fn column<'a>(columns: &'a Columns, expr: &Expr) -> Option<&'a Column> {
    let Columns::Named(columns) = columns else {
        return None;
    };
    match expr {
        Expr::Field(name) => columns
            .iter()
            .find(|column| column.alias.as_ref() == Some(name)),
        Expr::Literal(Value::Number(place)) => {
            let place = usize::try_from(place.as_u64()?).ok()?;
            columns.get(place.checked_sub(1)?)
        }
        _ => None,
    }
}

impl Order {
    /// The order, by the column of `columns` that it names or numbers, if it does.
    pub(super) fn on(self, columns: &Columns) -> Self {
        let Some(column) = column(columns, &self.expr) else {
            return self;
        };
        let (field, expr) = (column.item.name().to_owned(), column.item.expr());
        Self {
            field,
            expr,
            ..self
        }
    }
}

impl Parser<'_> {
    /// Whether `DISTINCT` starts the columns.
    pub(super) fn is_distinct(&mut self) -> bool {
        let names_a_column = matches!(
            self.tokens.get(self.at + 1),
            None | Some((Token::Symbol(","), _))
        ) || matches!(self.tokens.get(self.at + 1), Some((Token::Name(word), _)) if word.eq_ignore_ascii_case("FROM"));
        !names_a_column && self.take_keyword("DISTINCT")
    }

    /// What to group by: a field or an expression, or a column by its alias or its place.
    pub(super) fn group(&mut self, columns: &Columns) -> Result<Expr, SqlError> {
        let written = self.condition()?;
        if let Some(column) = column(columns, &written) {
            let expr = column.item.expr();
            return if expr.has_aggregate() {
                Err(self.unexpected_before())
            } else {
                Ok(expr)
            };
        }
        match &written {
            Expr::Literal(Value::Number(place)) => Err(SqlError::semantic(format!(
                "Ordinal [{place}] is out of bound of select item list"
            ))),
            _ if written.has_aggregate() => Err(self.unexpected_before()),
            _ => Ok(written),
        }
    }
}

#[cfg(test)]
mod tests;
