//! The conditions of `WHERE` and `HAVING`, and the aggregate calls of columns, `HAVING` and `ORDER BY`.

use serde_json::Value;

use super::{Aggregate, Condition, Function, Op, Parser, is_reserved, number};
use crate::sql::{
    SqlError,
    expression::{self, Dialect, Expr},
    lexer::Token,
};

impl Parser {
    pub(super) fn or(&mut self) -> Result<Condition, SqlError> {
        let mut left = self.and()?;
        while self.take_keyword("OR") {
            left = Condition::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Condition, SqlError> {
        let mut left = self.not()?;
        while self.take_keyword("AND") {
            left = Condition::And(Box::new(left), Box::new(self.not()?));
        }
        Ok(left)
    }

    fn not(&mut self) -> Result<Condition, SqlError> {
        if self.take_keyword("NOT") {
            return Ok(Condition::Not(Box::new(self.not()?)));
        }
        if self.take_symbol("(") {
            let inner = self.or()?;
            self.symbol(")")?;
            return Ok(inner);
        }
        self.predicate()
    }

    fn predicate(&mut self) -> Result<Condition, SqlError> {
        let field = self.operand()?;
        if self.take_keyword("IS") {
            let negated = self.take_keyword("NOT");
            self.keyword("NULL")?;
            return Ok(Condition::Null { field, negated });
        }
        let negated = self.take_keyword("NOT");
        if self.take_keyword("IN") {
            self.symbol("(")?;
            let mut values = vec![self.literal()?];
            while self.take_symbol(",") {
                values.push(self.literal()?);
            }
            self.symbol(")")?;
            return Ok(Condition::In {
                field,
                values,
                negated,
            });
        }
        if self.take_keyword("BETWEEN") {
            let low = self.literal()?;
            self.keyword("AND")?;
            let high = self.literal()?;
            return Ok(Condition::Between {
                field,
                low,
                high,
                negated,
            });
        }
        if self.take_keyword("LIKE") {
            let Value::String(pattern) = self.literal()? else {
                return Err(self.unexpected_before());
            };
            return Ok(Condition::Like {
                field,
                pattern,
                negated,
            });
        }
        if negated {
            return Err(self.unexpected());
        }
        let op = match self.tokens.get(self.at) {
            Some((Token::Symbol("="), _)) => Op::Eq,
            Some((Token::Symbol("!=" | "<>"), _)) => Op::Ne,
            Some((Token::Symbol("<"), _)) => Op::Lt,
            Some((Token::Symbol("<="), _)) => Op::Le,
            Some((Token::Symbol(">"), _)) => Op::Gt,
            Some((Token::Symbol(">="), _)) => Op::Ge,
            _ => return Err(self.unexpected()),
        };
        self.at += 1;
        let value = self.literal()?;
        Ok(Condition::Compare { field, op, value })
    }

    fn literal(&mut self) -> Result<Value, SqlError> {
        let value = match self.tokens.get(self.at) {
            Some((Token::Text(text), _)) => Value::String(text.clone()),
            Some((Token::Number(text), _)) => number(text).ok_or_else(|| self.unexpected())?,
            Some((Token::Name(word), _)) if word.eq_ignore_ascii_case("TRUE") => Value::Bool(true),
            Some((Token::Name(word), _)) if word.eq_ignore_ascii_case("FALSE") => {
                Value::Bool(false)
            }
            _ => return Err(self.unexpected()),
        };
        self.at += 1;
        Ok(value)
    }

    /// The condition of a `WHERE`, any expression.
    pub(super) fn condition(&mut self) -> Result<Expr, SqlError> {
        let mut at = self.at;
        let expr = expression::parse(&self.tokens, &mut at, Dialect::Sql, is_reserved)
            .map_err(|bad| self.unexpected_at(bad))?;
        self.at = at;
        Ok(expr)
    }

    /// A field, or an aggregate call by the name it is written with.
    pub(super) fn operand(&mut self) -> Result<String, SqlError> {
        match self.aggregate()? {
            Some(aggregate) => Ok(aggregate.name),
            None => self.name(),
        }
    }

    /// An aggregate call, `count(*)`, `sum(n)`, `count(DISTINCT k)`, or `None` where none starts.
    pub(super) fn aggregate(&mut self) -> Result<Option<Aggregate>, SqlError> {
        let Some((Token::Name(word), _)) = self.tokens.get(self.at) else {
            return Ok(None);
        };
        let Some(function) = Function::named(word) else {
            return Ok(None);
        };
        if !matches!(self.tokens.get(self.at + 1), Some((Token::Symbol("("), _))) {
            return Ok(None);
        }
        let written = word.clone();
        self.at += 2;
        let distinct = self.take_keyword("DISTINCT");
        let field = if function == Function::Count && !distinct && self.take_symbol("*") {
            None
        } else {
            Some(self.name()?)
        };
        self.symbol(")")?;
        let argument = field.as_deref().unwrap_or("*");
        let name = if distinct {
            format!("{written}(DISTINCT {argument})")
        } else {
            format!("{written}({argument})")
        };
        Ok(Some(Aggregate {
            function,
            field,
            distinct,
            name,
        }))
    }
}
