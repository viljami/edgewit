//! What a statement's names stand for: a field written with its index's name or alias (`e.k`), a column by its alias or
//! its number in `GROUP BY` and `ORDER BY`, and the columns that `DISTINCT` tells rows apart by.

use serde_json::Value;

use super::{Column, Columns, Item, Order, Parser, Token, is_reserved, number};
use crate::sql::{SqlError, expression::Expr};

/// `tokens` with the name or the alias of the index left out of the fields' names: `SELECT e.k FROM ex e` asks for `k`.
pub(super) fn unqualified(mut tokens: Vec<(Token, usize)>) -> Vec<(Token, usize)> {
    let mut depth = 0_usize;
    let from = tokens.iter().position(|(token, _)| match token {
        Token::Symbol("(") => {
            depth += 1;
            false
        }
        Token::Symbol(")") => {
            depth = depth.saturating_sub(1);
            false
        }
        // `EXTRACT(DAY FROM ts)` names no index.
        Token::Name(word) => depth == 0 && word.eq_ignore_ascii_case("FROM"),
        _ => false,
    });
    let Some(from) = from else {
        return tokens;
    };
    let word_at = |at: usize| match tokens.get(at) {
        Some((Token::Name(word), _)) if !is_reserved(word) => Some(word.clone()),
        Some((Token::Quoted(word), _)) => Some(word.clone()),
        _ => None,
    };
    let is_as = matches!(tokens.get(from + 2), Some((Token::Name(word), _)) if word.eq_ignore_ascii_case("AS"));
    let names = [word_at(from + 1), word_at(from + 2 + usize::from(is_as))];
    let prefixes: Vec<String> = names
        .into_iter()
        .flatten()
        .map(|name| format!("{name}."))
        .collect();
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
    tokens
}

/// The fields of `columns`, by which `DISTINCT` tells rows apart.
pub(super) fn distinct(columns: &Columns) -> Result<Vec<String>, SqlError> {
    let fields = match columns {
        Columns::Named(columns) => columns
            .iter()
            .map(|column| match &column.item {
                Item::Field(name) => Some(name.clone()),
                Item::Aggregate(_) | Item::Expression(_) => None,
            })
            .collect(),
        Columns::All => None,
    };
    fields.ok_or_else(|| SqlError::unsupported("DISTINCT of more than fields"))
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
        let field = column.item.name().to_owned();
        let expr = match &column.item {
            Item::Expression(expression) => expression.expr.clone(),
            Item::Field(_) | Item::Aggregate(_) => Expr::Field(field.clone()),
        };
        Self {
            field,
            expr,
            ..self
        }
    }
}

impl Parser {
    /// Whether `DISTINCT` starts the columns.
    pub(super) fn is_distinct(&mut self) -> bool {
        let names_a_column = matches!(
            self.tokens.get(self.at + 1),
            None | Some((Token::Symbol(","), _))
        ) || matches!(self.tokens.get(self.at + 1), Some((Token::Name(word), _)) if word.eq_ignore_ascii_case("FROM"));
        !names_a_column && self.take_keyword("DISTINCT")
    }

    /// A field to group by, by its name, or as a column by its alias or its place.
    pub(super) fn group(&mut self, columns: &Columns) -> Result<String, SqlError> {
        let written = match self.tokens.get(self.at) {
            Some((Token::Number(text), _)) => {
                let place = number(text).ok_or_else(|| self.unexpected())?;
                self.at += 1;
                Expr::Literal(place)
            }
            _ => Expr::Field(self.name()?),
        };
        match (
            column(columns, &written).map(|column| &column.item),
            written,
        ) {
            (Some(Item::Field(name)), _) => Ok(name.clone()),
            (None, Expr::Field(name)) => Ok(name),
            (Some(Item::Expression(_)), _) => {
                Err(SqlError::unsupported("An expression in GROUP BY"))
            }
            _ => Err(self.unexpected_before()),
        }
    }
}

#[cfg(test)]
mod tests;
