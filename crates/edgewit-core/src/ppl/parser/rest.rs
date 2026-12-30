//! `rest '/_cluster/health'` (ADR 0485), which starts a query with the answer of an API as a text.

use super::{Command, Parser};
use crate::{
    ppl::{command::Rest, illegal},
    sql::{SqlError, lexer::Token},
};

/// The one API that OpenSearch lets a query ask.
const HEALTH: &str = "/_cluster/health";

impl Parser {
    /// `'/_cluster/health' [local=true] [count=1]`; the last of several arguments of a name.
    pub(super) fn rest(&mut self) -> Result<Command, SqlError> {
        let path = self.text()?;
        if path.trim().is_empty() {
            return Err(illegal(format!(
                "rest endpoint must be a non-empty path. Only the following endpoints are supported: [{HEALTH}]"
            )));
        }
        if path != HEALTH {
            return Err(illegal(format!(
                "rest endpoint [{path}] is not allow-listed. Only the following endpoints are supported: [{HEALTH}]"
            )));
        }
        let refused = |what: String| illegal(format!("rest endpoint [{HEALTH}] {what}"));
        let mut rest = Rest::default();
        while !self.is_done() {
            if self.option("count")? {
                let count = self.whole()?;
                let count = u64::try_from(count).map_err(|_| {
                    refused(format!(
                        "count must be a non-negative integer, got [{count}]"
                    ))
                })?;
                rest.most = Some(count);
                continue;
            }
            let name = self.name()?;
            self.symbol("=")?;
            let is_text = matches!(self.tokens.get(self.at), Some((Token::Text(_), _)));
            let value = match self.tokens.get(self.at) {
                Some((Token::Text(text) | Token::Name(text) | Token::Number(text), _)) => {
                    text.clone()
                }
                _ => return Err(self.unexpected()),
            };
            self.at += 1;
            if is_text && name.eq_ignore_ascii_case("timeout") {
                return Err(refused(
                    "does not support the timeout argument yet".to_owned(),
                ));
            }
            if name != "local" {
                return Err(refused(format!(
                    "does not accept arg [{name}]. Allowed args: [local]"
                )));
            }
            rest.is_local = match value.to_ascii_lowercase().as_str() {
                "true" => true,
                "false" => false,
                _ => {
                    return Err(refused(format!(
                        "arg [local] has an unsupported value [{value}]. Allowed values: [false, true]"
                    )));
                }
            };
        }
        Ok(Command::Rest(rest))
    }
}

#[cfg(test)]
mod tests;
