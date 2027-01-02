//! `source = prom.query_range('up', 1704067200, 1704070800, '14s')` (ADR 0513).

use serde_json::Value;

use super::{Command, Parser};
use crate::{
    ppl::command::Outside,
    sql::{SqlError, lexer::Token, parser::number},
};

impl Parser {
    /// The function of a data source that is called here, if one is.
    pub(super) fn outside(&mut self) -> Result<Option<Command>, SqlError> {
        let from = self.at;
        let name = self.name().unwrap_or_default();
        let called = name.split_once('.').filter(|_| self.take_symbol("("));
        let Some((source, function)) = called else {
            self.at = from;
            return Ok(None);
        };
        let (source, function) = (source.to_owned(), function.to_owned());
        let arguments = self.list(Self::given)?;
        self.symbol(")")?;
        Ok(Some(Command::Outside(Outside {
            source,
            function,
            arguments,
        })))
    }

    /// `query='up'` or `'up'`.
    fn given(&mut self) -> Result<(Option<String>, Value), SqlError> {
        let name = if matches!(self.tokens.get(self.at), Some((Token::Name(_), _))) {
            let name = self.name()?;
            self.symbol("=")?;
            Some(name)
        } else {
            None
        };
        let value = match self.tokens.get(self.at) {
            Some((Token::Text(text), _)) => text.clone().into(),
            Some((Token::Number(text), _)) => number(text).ok_or_else(|| self.unexpected())?,
            _ => return Err(self.unexpected()),
        };
        self.at += 1;
        Ok((name, value))
    }
}

#[cfg(test)]
mod tests;
