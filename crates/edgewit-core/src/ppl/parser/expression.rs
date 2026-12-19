//! PPL's conditions: comparisons (`=` or `==`, `!=` or `<>`, `<`, `<=`, `>`, `>=`), `[NOT] IN (...)`, `isnull(f)`,
//! `isnotnull(f)`, `like(f, 'p')`, a bare boolean field, `NOT`, `AND`, `OR` and parentheses.

use serde_json::Value;

use super::Parser;
use crate::sql::{
    SqlError,
    lexer::Token,
    parser::{Condition, Op},
};

impl Parser {
    pub(super) fn or(&mut self) -> Result<Condition, SqlError> {
        let mut left = self.and()?;
        while self.take_keyword("or") {
            left = Condition::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Condition, SqlError> {
        let mut left = self.not()?;
        while self.take_keyword("and") {
            left = Condition::And(Box::new(left), Box::new(self.not()?));
        }
        Ok(left)
    }

    fn not(&mut self) -> Result<Condition, SqlError> {
        if self.take_keyword("not") {
            return Ok(Condition::Not(Box::new(self.not()?)));
        }
        if self.take_symbol("(") {
            let inner = self.or()?;
            self.symbol(")")?;
            return Ok(inner);
        }
        if let Some(condition) = self.function()? {
            return Ok(condition);
        }
        self.predicate()
    }

    /// `isnull(f)`, `isnotnull(f)` or `like(f, 'p')`, or `None` where none starts.
    fn function(&mut self) -> Result<Option<Condition>, SqlError> {
        let Some((Token::Name(word), _)) = self.tokens.get(self.at) else {
            return Ok(None);
        };
        let word = word.to_ascii_lowercase();
        if !matches!(word.as_str(), "isnull" | "isnotnull" | "like")
            || !matches!(self.tokens.get(self.at + 1), Some((Token::Symbol("("), _)))
        {
            return Ok(None);
        }
        self.at += 2;
        let field = self.name()?;
        let condition = if word == "like" {
            self.symbol(",")?;
            let Value::String(pattern) = self.literal()? else {
                self.at -= 1;
                return Err(self.unexpected());
            };
            Condition::Like {
                field,
                pattern,
                negated: false,
            }
        } else {
            Condition::Null {
                field,
                negated: word == "isnotnull",
            }
        };
        self.symbol(")")?;
        Ok(Some(condition))
    }

    fn predicate(&mut self) -> Result<Condition, SqlError> {
        let field = self.name()?;
        let negated = self.take_keyword("not");
        if self.take_keyword("in") {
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
        if negated {
            return Err(self.unexpected());
        }
        let op = match self.tokens.get(self.at) {
            Some((Token::Symbol("=" | "=="), _)) => Op::Eq,
            Some((Token::Symbol("!=" | "<>"), _)) => Op::Ne,
            Some((Token::Symbol("<"), _)) => Op::Lt,
            Some((Token::Symbol("<="), _)) => Op::Le,
            Some((Token::Symbol(">"), _)) => Op::Gt,
            Some((Token::Symbol(">="), _)) => Op::Ge,
            // A bare field reads as `field = true`.
            _ => {
                return Ok(Condition::Compare {
                    field,
                    op: Op::Eq,
                    value: Value::Bool(true),
                });
            }
        };
        self.at += 1;
        let value = self.literal()?;
        Ok(Condition::Compare { field, op, value })
    }
}
