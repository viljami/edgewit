//! The searches in brackets of a `where`, an `eval` or a `stats` (ADR 0447), read before the expressions that they stand in.

use super::{Parser, Token};
use crate::sql::SqlError;

impl Parser {
    /// Reads each `[source=...]` from here to the end of the command, and leaves one token in its place.
    pub(super) fn searches_read(&mut self) -> Result<(), SqlError> {
        let start = self.at;
        let mut depth = 0_usize;
        while let Some((token, place)) = self.tokens.get(self.at) {
            match token {
                Token::Symbol("[") if self.is_search() => {
                    let (open, place) = (self.at, *place);
                    let query = self.search()?;
                    let token = Token::Search(Box::new(query));
                    self.tokens.splice(open..self.at, [(token, place)]);
                    self.at = open;
                }
                Token::Symbol("[") => depth += 1,
                Token::Symbol("]") if depth == 0 => break,
                Token::Symbol("]") => depth -= 1,
                Token::Symbol("|") => break,
                _ => {}
            }
            self.at += 1;
        }
        self.at = start;
        Ok(())
    }

    /// Whether the bracket that is here has a search in it, not a list of names.
    fn is_search(&self) -> bool {
        let is_name = |at: usize, name: &str| matches!(self.tokens.get(at), Some((Token::Name(word), _)) if word.eq_ignore_ascii_case(name));
        let at = self.at + 1 + usize::from(is_name(self.at + 1, "search"));
        is_name(at, "source") && matches!(self.tokens.get(at + 1), Some((Token::Symbol("="), _)))
    }
}

#[cfg(test)]
mod tests;
