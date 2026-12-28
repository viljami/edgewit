//! The searches in brackets of PPL (ADR 0447), each read before as one token.

use super::{Expr, Reader, Token, negated_if};
use crate::ppl::{
    parser::Query,
    subsearch::{Ask, Subsearch},
};

/// What is asked of `query`, as an expression.
pub(super) fn search(ask: Ask, query: Query) -> Expr {
    Expr::Search(Box::new(Subsearch { ask, query }))
}

impl Reader<'_> {
    /// The search right after `word`, which is here, and moves past both.
    pub(super) fn search_after(&mut self, word: &str) -> Option<Query> {
        let Some(Token::Search(query)) = self.after(1).filter(|_| self.is_word(0, word)) else {
            return None;
        };
        let query = Query::clone(query);
        self.at += 2;
        Some(query)
    }

    /// `(a, b) [not] in [...]`, `None` for anything else.
    pub(super) fn values_among(&mut self) -> Result<Option<Expr>, usize> {
        let Some(end) = self.values_end() else {
            return Ok(None);
        };
        self.at += 1;
        let mut values = vec![self.additive()?];
        while self.take_symbol(",") {
            values.push(self.additive()?);
        }
        if self.at != end {
            return Err(self.at);
        }
        self.at += 1;
        let negated = self.take_word("NOT");
        let query = self.search_after("IN").ok_or(self.at)?;
        Ok(Some(negated_if(negated, search(Ask::In(values), query))))
    }

    /// The place of the `)` of the parentheses that start here, where `[not] in [...]` comes after it.
    fn values_end(&self) -> Option<usize> {
        if !matches!(self.token(), Some(Token::Symbol("("))) {
            return None;
        }
        let mut depth = 0_usize;
        for (at, (token, _)) in self.tokens.iter().enumerate().skip(self.at) {
            match token {
                Token::Symbol("(") => depth += 1,
                Token::Symbol(")") => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                let after = at + 1 - self.at;
                let after = after + usize::from(self.is_word(after, "NOT"));
                let is_search = matches!(self.after(after + 1), Some(Token::Search(_)));
                return (is_search && self.is_word(after, "IN")).then_some(at);
            }
        }
        None
    }
}
