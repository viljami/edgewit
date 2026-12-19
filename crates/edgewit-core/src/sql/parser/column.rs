//! A column of a `SELECT`: an aggregate, a field or an expression (ADR 0050), and its alias.

use super::{Column, Expression, Item, Parser, Token, is_reserved};
use crate::sql::{
    SqlError,
    expression::{self, Dialect, Expr},
};

impl Parser {
    pub(super) fn column(&mut self) -> Result<Column, SqlError> {
        let item = match self.aggregate()? {
            Some(aggregate) => Item::Aggregate(aggregate),
            None => self.item()?,
        };
        // `AS` is optional before an alias.
        let named = self.take_keyword("AS")
            || matches!(self.tokens.get(self.at), Some((Token::Name(word), _)) if !is_reserved(word))
            || matches!(self.tokens.get(self.at), Some((Token::Quoted(_), _)));
        let alias = if named { Some(self.name()?) } else { None };
        Ok(Column { item, alias })
    }

    /// A field, or an expression named as written, without the spaces after it.
    fn item(&mut self) -> Result<Item, SqlError> {
        let start = self.at;
        let mut at = self.at;
        let expr = expression::parse(&self.tokens, &mut at, Dialect::Sql, is_reserved)
            .map_err(|bad| self.unexpected_at(bad))?;
        self.at = at;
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
