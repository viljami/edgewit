//! `stats`: aggregates of the rows, by fields and by the steps of a time or a number (ADR 0239).

use super::{Command, Parser};
use crate::sql::{
    SqlError,
    expression::{self, Expr, Join, Step},
    lexer::Token,
    parser::{Column, Columns, Expression, Item, Select},
};

impl Parser {
    /// `[partitions=1] [bucket_nullable=false] <aggregate> [as <name>], ... [by [span(<field>, <step>) [as <name>],] <field>, ...]`.
    pub(super) fn stats(&mut self) -> Result<Command, SqlError> {
        // How many threads count is OpenSearch's to say, and changes no answer.
        if self.take_keyword("partitions") {
            self.symbol("=")?;
            self.count()?;
        }
        let mut is_nullable = true;
        if self.take_keyword("bucket_nullable") {
            self.symbol("=")?;
            is_nullable = self.take_keyword("true");
            if !is_nullable {
                self.keyword("false")?;
            }
        }
        let mut columns = self.list(Self::aggregate)?;
        let mut fields = Vec::new();
        let mut span = None;
        if self.take_keyword("by") {
            loop {
                if span.is_none() && self.is_span() {
                    span = Some(self.span()?);
                    // Fields come after a span only where it is the first.
                    if !fields.is_empty() || !self.take_symbol(",") {
                        break;
                    }
                } else {
                    fields.push(self.name()?);
                    if !self.take_symbol(",") {
                        break;
                    }
                }
            }
        }
        let mut group: Vec<Expr> = fields.iter().cloned().map(Expr::Field).collect();
        let mut present = if is_nullable {
            Vec::new()
        } else {
            group.clone()
        };
        if let Some(column) = span {
            let expr = column.item.expr();
            if !is_nullable || matches!(&expr, Expr::Span(_, step) if step.unit.is_some()) {
                present.push(expr.clone());
            }
            group.push(expr);
            columns.push(column);
        }
        columns.extend(fields.into_iter().map(|field| Column {
            item: Item::Field(field),
            alias: None,
        }));
        let having = present
            .into_iter()
            .map(|expr| Expr::Not(Box::new(Expr::IsNull(Box::new(expr)))))
            .reduce(|left, right| Expr::Join(Join::And, Box::new(left), Box::new(right)));
        Ok(Command::Stats(Box::new(Select {
            columns: Columns::Named(columns),
            group,
            having,
            ..Select::default()
        })))
    }

    /// `eventstats`, with the options and groups of `stats`.
    pub(super) fn eventstats(&mut self) -> Result<Command, SqlError> {
        let Command::Stats(select) = self.stats()? else {
            return Err(self.unexpected());
        };
        Ok(Command::Eventstats(select))
    }

    /// An aggregate, named as written, and its alias.
    fn aggregate(&mut self) -> Result<Column, SqlError> {
        let start = self.at;
        let mut at = start;
        let read = expression::aggregate(&self.tokens, &mut at);
        self.at = read.as_ref().map_or_else(|bad| *bad, |_| at);
        let aggregate = read.map_err(|_| self.unexpected())?;
        let name = self.written(start);
        self.named(aggregate.into(), name)
    }

    fn is_span(&self) -> bool {
        matches!(self.tokens.get(self.at), Some((Token::Name(word), _)) if word.eq_ignore_ascii_case("span"))
            && matches!(self.tokens.get(self.at + 1), Some((Token::Symbol("("), _)))
    }

    /// `span(<field>, <step>)`, named without spaces, and its alias.
    fn span(&mut self) -> Result<Column, SqlError> {
        self.at += 2;
        let field = self.name()?;
        self.symbol(",")?;
        let start = self.at;
        let Some((Token::Number(_), from)) = self.tokens.get(start) else {
            return Err(self.unexpected());
        };
        let from = *from;
        self.at += 1;
        // The unit is a name of its own, right after the number.
        if let Some((Token::Name(_), unit)) = self.tokens.get(self.at)
            && self.written(start).chars().count() == unit - from
        {
            self.at += 1;
        }
        let written = self.written(start);
        let Some(step) = Step::read(&written) else {
            self.at = start;
            return Err(self.unexpected());
        };
        self.symbol(")")?;
        let name = format!("span({field},{written})");
        self.named(Expr::Span(Box::new(Expr::Field(field)), step), name)
    }

    fn named(&mut self, expr: Expr, name: String) -> Result<Column, SqlError> {
        let alias = if self.take_keyword("as") {
            Some(self.name()?)
        } else {
            None
        };
        Ok(Column {
            item: Item::Expression(Expression { expr, name }),
            alias,
        })
    }

    /// The query from the token `start` up to the current one, without the spaces after it.
    fn written(&self, start: usize) -> String {
        let place = |at: usize| {
            let token = self.tokens.get(at);
            token.map_or(self.text.chars().count(), |(_, place)| *place)
        };
        let from = place(start);
        let text = self.text.chars().skip(from).take(place(self.at) - from);
        text.collect::<String>().trim_end().to_owned()
    }
}

#[cfg(test)]
mod tests;
