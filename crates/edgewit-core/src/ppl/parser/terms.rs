//! The words that are searched for beside the source (ADR 0485): `error`, `"a phrase"`, `status>=500`, `level in (a, b)` and
//! `earliest=-1d`, joined by `not`, `or` and `and`, in that order, unlike in other languages.

use super::{Parser, invalid};
use crate::{
    ppl::{
        terms::{Comparison, Term, Value},
        times,
    },
    sql::{SqlError, lexer::Token},
};

const COMPARISONS: &[(&str, Comparison)] = &[
    ("=", Comparison::Equal),
    ("!=", Comparison::NotEqual),
    ("<", Comparison::Less),
    ("<=", Comparison::AtMost),
    (">", Comparison::Greater),
    (">=", Comparison::AtLeast),
];

/// What `earliest` and `latest` compare.
const TIME: &str = "@timestamp";

impl Parser {
    /// Adds the terms from here to the end of the search, or to its source, to `terms`.
    pub(super) fn terms(
        &mut self,
        terms: &mut Vec<Term>,
        has_source: bool,
    ) -> Result<(), SqlError> {
        while !self.is_done() && (has_source || !self.is_at_source()) {
            terms.push(self.joined_terms()?);
        }
        Ok(())
    }

    /// Whether the source is next: the last `source=` or `index=` of the search. One before it compares a field.
    pub(super) fn is_at_source(&self) -> bool {
        self.names_source(self.at) && !self.has_later_source()
    }

    fn names_source(&self, at: usize) -> bool {
        let is_word = matches!(self.tokens.get(at), Some((Token::Name(word), _))
            if ["source", "index"].iter().any(|source| word.eq_ignore_ascii_case(source)));
        is_word && matches!(self.tokens.get(at + 1), Some((Token::Symbol("="), _)))
    }

    /// Whether another term names a source before the search ends. In brackets, after `or` or with a text it cannot, and a
    /// comma goes on with the source before it.
    fn has_later_source(&self) -> bool {
        let mut depth = 0_usize;
        for at in self.at + 1..self.tokens.len() {
            match &self.tokens[at].0 {
                Token::Symbol("|" | "]" | ",") if depth == 0 => return false,
                Token::Symbol("(") => depth += 1,
                Token::Symbol(")") => depth = depth.saturating_sub(1),
                _ if depth == 0 && self.names_later_source(at) => return true,
                _ => {}
            }
        }
        false
    }

    fn names_later_source(&self, at: usize) -> bool {
        let is_joined = matches!(&self.tokens[at - 1].0, Token::Name(word)
            if ["and", "or", "not"].iter().any(|joins| word.eq_ignore_ascii_case(joins)));
        let is_name = matches!(
            self.tokens.get(at + 2),
            Some((Token::Name(_) | Token::Quoted(_), _))
        );
        self.names_source(at) && is_name && !is_joined
    }

    /// `a and b`, where each of them may be `c or d`.
    fn joined_terms(&mut self) -> Result<Term, SqlError> {
        let mut term = self.either_term()?;
        while self.take_keyword("and") {
            term = Term::Both(Box::new(term), Box::new(self.either_term()?));
        }
        Ok(term)
    }

    fn either_term(&mut self) -> Result<Term, SqlError> {
        let mut term = self.term()?;
        while self.take_keyword("or") {
            term = Term::Either(Box::new(term), Box::new(self.term()?));
        }
        Ok(term)
    }

    fn term(&mut self) -> Result<Term, SqlError> {
        if self.take_keyword("not") {
            return Ok(Term::Not(Box::new(self.term()?)));
        }
        if self.take_symbol("(") {
            let term = self.joined_terms()?;
            self.symbol(")")?;
            return Ok(Term::Group(Box::new(term)));
        }
        let next = self.tokens.get(self.at + 1).map(|(token, _)| token);
        let field = match self.tokens.get(self.at) {
            Some((Token::Name(name) | Token::Quoted(name), _)) => name.clone(),
            _ => return self.value().map(Term::Anywhere),
        };
        match next {
            Some(Token::Symbol(symbol)) => {
                let known = COMPARISONS.iter().find(|(known, _)| known == symbol);
                if let Some((symbol, comparison)) = known {
                    self.at += 2;
                    if *symbol == "="
                        && let Some(time) = self.time(&field)?
                    {
                        return Ok(time);
                    }
                    return Ok(Term::Field(field, *comparison, self.value()?));
                }
            }
            Some(Token::Name(word)) if word.eq_ignore_ascii_case("in") => {
                if let Some((Token::Symbol("("), _)) = self.tokens.get(self.at + 2) {
                    self.at += 3;
                    let values = self.list(Self::value)?;
                    self.symbol(")")?;
                    return Ok(Term::OneOf(field, values));
                }
            }
            _ => (),
        }
        self.value().map(Term::Anywhere)
    }

    fn value(&mut self) -> Result<Value, SqlError> {
        let is_positive = self.peek_symbol("+")
            && matches!(self.tokens.get(self.at + 1), Some((Token::Number(_), _)));
        if is_positive {
            self.at += 1;
        }
        let value = match self.tokens.get(self.at) {
            Some((Token::Text(text), _)) => Value {
                text: text.clone(),
                is_quoted: true,
                is_number: false,
            },
            Some((Token::Number(text), _)) => number(text),
            Some((Token::Name(word), _)) if !is_reserved(word) => {
                let is_bool = ["true", "false"]
                    .iter()
                    .any(|value| word.eq_ignore_ascii_case(value));
                Value {
                    text: if is_bool {
                        word.to_ascii_lowercase()
                    } else {
                        word.clone()
                    },
                    is_quoted: false,
                    is_number: false,
                }
            }
            _ => return Err(self.unexpected()),
        };
        self.at += 1;
        Ok(value)
    }

    /// What `earliest=` and `latest=` say of the time, the value being next; `None` for any other `field`.
    fn time(&mut self, field: &str) -> Result<Option<Term>, SqlError> {
        let comparison = if field.eq_ignore_ascii_case("earliest") {
            Comparison::AtLeast
        } else if field.eq_ignore_ascii_case("latest") {
            Comparison::AtMost
        } else {
            return Ok(None);
        };
        let text = match self.tokens.get(self.at) {
            None => return Err(self.unexpected()),
            Some((Token::Text(text), _)) => {
                let text = text.clone();
                self.at += 1;
                times::read(&text, crate::search::now())
            }
            Some(_) => times::unquoted(&self.unbroken(), crate::search::now()),
        };
        let value = Value {
            text: text.map_err(invalid)?,
            is_quoted: false,
            is_number: false,
        };
        Ok(Some(Term::Field(TIME.to_owned(), comparison, value)))
    }

    /// The characters from here to the next space, `|` or bracket, whose tokens are passed over: `-1d@d` is several.
    fn unbroken(&mut self) -> String {
        let Some((_, start)) = self.tokens.get(self.at) else {
            return String::new();
        };
        let ends = |c: &char| c.is_whitespace() || matches!(c, '|' | ']');
        let chars = self.text.chars().skip(*start);
        let text: String = chars.take_while(|c| !ends(c)).collect();
        // The `)` of `(earliest=-1d)` is not of the time, that of `now()` is.
        let text = match text.split_once(')') {
            Some((before, _)) if before.ends_with('(') => format!("{before})"),
            Some((before, _)) => before.to_owned(),
            None => text,
        };
        let end = start + text.chars().count();
        while self.tokens.get(self.at).is_some_and(|(_, at)| *at < end) {
            self.at += 1;
        }
        text
    }
}

/// Whether `word` only joins terms.
fn is_reserved(word: &str) -> bool {
    ["and", "or", "not", "xor", "in", "is", "null"]
        .iter()
        .any(|reserved| word.eq_ignore_ascii_case(reserved))
}

/// The number that `text` is, as Java writes it where it has an exponent.
fn number(text: &str) -> Value {
    let has_exponent = text.contains(['e', 'E']);
    let written = text.parse::<f64>().ok().filter(|_| has_exponent);
    Value {
        text: written.map_or_else(|| text.to_owned(), |number| format!("{number:?}")),
        is_quoted: false,
        // `10.0.0.1` is none.
        is_number: text.parse::<f64>().is_ok(),
    }
}

#[cfg(test)]
mod tests;
