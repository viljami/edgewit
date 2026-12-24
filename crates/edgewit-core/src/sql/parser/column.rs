//! A column of a `SELECT`: an aggregate, a field or an expression (ADR 0050), and its alias.

use super::{Column, Expression, Item, Parser, Token, is_reserved};
use crate::sql::{SqlError, expression::Expr};

impl Parser {
    pub(super) fn column(&mut self) -> Result<Column, SqlError> {
        let item = match self.aggregate()? {
            Some(aggregate) => Item::Aggregate(aggregate),
            None => self.item()?,
        };
        let alias = if self.is_alias() {
            Some(self.name()?)
        } else {
            None
        };
        Ok(Column { item, alias })
    }

    /// Whether an alias comes next, after an optional `AS`.
    pub(super) fn is_alias(&mut self) -> bool {
        self.take_keyword("AS")
            || match self.tokens.get(self.at) {
                Some((Token::Name(word), _)) => !is_reserved(word),
                Some((Token::Quoted(_), _)) => true,
                _ => false,
            }
    }

    /// A field, or an expression named as written, without the spaces after it.
    pub(super) fn item(&mut self) -> Result<Item, SqlError> {
        let start = self.at;
        let expr = self.condition()?;
        if let Expr::Field(name) = expr {
            return Ok(Item::Field(name));
        }
        let from = self.tokens[start].1;
        let end = self
            .tokens
            .get(self.at)
            .map_or(self.text.chars().count(), |(_, next)| *next);
        let name: String = self.text.chars().skip(from).take(end - from).collect();
        Ok(Item::Expression(Expression {
            expr,
            name: name.trim_end().to_owned(),
        }))
    }
}
