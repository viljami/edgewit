//! The commands that compute or reduce rows (ADR 0050): `eval`, `dedup`, `top` and `rare`.

use super::{Command, Parser};
use crate::sql::{
    SqlError,
    expression::{self, Dialect, Expr},
    lexer::Token,
};

impl Parser {
    pub(super) fn eval(&mut self) -> Result<Command, SqlError> {
        self.list(|parser| {
            let name = parser.name()?;
            parser.symbol("=")?;
            Ok((name, parser.expression()?))
        })
        .map(Command::Eval)
    }

    /// An expression: the value of an `eval`, or the condition of a `where`.
    pub(super) fn expression(&mut self) -> Result<Expr, SqlError> {
        let mut at = self.at;
        let read = expression::parse(&self.tokens, &mut at, Dialect::Ppl, |_| false);
        self.at = read.as_ref().map_or_else(|bad| *bad, |_| at);
        read.map_err(|_| self.unexpected())
    }

    pub(super) fn dedup(&mut self) -> Result<Command, SqlError> {
        let count = self.optional_count(1)?;
        if count == 0 {
            let message = "Number of duplicate events must be greater than 0".to_owned();
            return Err(SqlError {
                status: 400,
                kind: "IllegalArgumentException".to_owned(),
                reason: message.clone(),
                details: message,
            });
        }
        let fields = self.list(Self::name)?;
        let mut keepempty = false;
        let mut consecutive = false;
        while let Some((Token::Name(word), _)) = self.tokens.get(self.at) {
            let option = word.to_ascii_lowercase();
            if !matches!(option.as_str(), "keepempty" | "consecutive") {
                break;
            }
            self.at += 1;
            self.symbol("=")?;
            let value = self.take_keyword("true");
            if !value {
                self.keyword("false")?;
            }
            if option == "keepempty" {
                keepempty = value;
            } else {
                consecutive = value;
            }
        }
        Ok(Command::Dedup {
            count,
            fields,
            keepempty,
            consecutive,
        })
    }

    pub(super) fn top(&mut self, rare: bool) -> Result<Command, SqlError> {
        let count = self.optional_count(10)?;
        let fields = self.list(Self::name)?;
        // Options such as `showcount=false` are not read: the plugin's grammar fails at their `=`.
        if matches!(self.tokens.get(self.at + 1), Some((Token::Symbol("="), _))) {
            self.at += 1;
            return Err(self.unexpected());
        }
        let by = if self.take_keyword("by") {
            self.list(Self::name)?
        } else {
            Vec::new()
        };
        Ok(Command::Top {
            rare,
            count,
            fields,
            by,
        })
    }

    /// A count, or `default` where none is written.
    pub(super) fn optional_count(&mut self, default: u64) -> Result<u64, SqlError> {
        if matches!(self.tokens.get(self.at), Some((Token::Number(_), _))) {
            self.count()
        } else {
            Ok(default)
        }
    }
}

#[cfg(test)]
mod tests;
