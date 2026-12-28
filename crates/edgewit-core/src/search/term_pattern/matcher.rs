//! Which terms a [`TermPattern`] finds.

use std::ops::{Bound, RangeBounds};

use super::{
    super::{
        column::Keywords,
        lucene_regex::{self, Regex},
    },
    Kind, TermPattern,
};
use crate::stop::Pace;

/// One element of a wildcard pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Piece {
    Char(char),
    /// An escaped character, which has its own case only.
    Exactly(char),
    One,
    Any,
}

/// Which terms a query finds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matcher {
    test: Test,
    /// What every matching term starts with, to narrow the scan of a sorted dictionary.
    prefix: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Test {
    /// The literal a pattern reduces to when it is `*literal`, `*literal*` or `literal`, matched on bytes without the
    /// glob walk.
    Literal(Shape, String),
    Glob {
        pieces: Vec<Piece>,
        case_insensitive: bool,
    },
    Regex(Regex),
    Between(Bound<String>, Bound<String>),
}

/// A pattern simple enough for a byte comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Exact,
    /// The letters `a` to `z` in either case, and only those, as OpenSearch has it.
    ExactAnyCase,
    Suffix,
    Contains,
}

impl Matcher {
    /// A prefix is a pattern that ends in `*`.
    ///
    /// # Errors
    ///
    /// Lucene's reason a regular expression does not parse.
    pub fn new(query: &TermPattern) -> Result<Self, String> {
        let fold = |c: char| {
            if query.case_insensitive {
                c.to_ascii_lowercase()
            } else {
                c
            }
        };
        let mut pieces = Vec::new();
        match query.kind {
            Kind::Regexp(flags) => {
                let regex = Regex::new(&query.value, flags, query.case_insensitive)?;
                // Defence in depth for paths that build a matcher without `compile`'s complexity check, such as
                // an `intervals` `regexp`: refuse an expression too large to match quickly.
                if regex.states() > lucene_regex::MAX_DETERMINIZED_STATES {
                    return Err(format!(
                        "Determinizing automaton would require more than {} states.",
                        lucene_regex::MAX_DETERMINIZED_STATES
                    ));
                }
                return Ok(Self::anywhere(Test::Regex(regex)));
            }
            Kind::Term if query.case_insensitive => {
                let test = Test::Literal(Shape::ExactAnyCase, query.value.clone());
                return Ok(Self::anywhere(test));
            }
            Kind::Term => pieces.extend(query.value.chars().map(Piece::Char)),
            Kind::Prefix => {
                pieces.extend(query.value.chars().map(|c| Piece::Char(fold(c))));
                pieces.push(Piece::Any);
            }
            Kind::Wildcard => pieces = glob(&query.value, query.case_insensitive),
        }
        if query.case_insensitive {
            return Ok(Self::anywhere(Test::Glob {
                pieces,
                case_insensitive: true,
            }));
        }
        let prefix = pieces
            .iter()
            .map_while(|piece| match piece {
                Piece::Char(c) => Some(*c),
                _ => None,
            })
            .collect();
        let test = match shape(&pieces) {
            Some((shape, literal)) => Test::Literal(shape, literal),
            None => Test::Glob {
                pieces,
                case_insensitive: false,
            },
        };
        Ok(Self { test, prefix })
    }

    /// Calls `visit` with each keyword of `column` that it finds, and its number there.
    ///
    /// # Errors
    ///
    /// Any failure to read them.
    pub fn each(
        &self,
        column: &Keywords,
        mut visit: impl FnMut(&[u8], u64),
    ) -> tantivy::Result<()> {
        let mut stream = column.dictionary().range().ge(self.first()).into_stream()?;
        let mut pace = Pace::default();
        while !pace.late() && stream.advance() {
            if self.is_past(stream.key()) {
                break;
            }
            if self.matches_bytes(stream.key()) {
                visit(stream.key(), stream.term_ord());
            }
        }
        Ok(())
    }

    /// The terms that start with `prefix`.
    #[must_use]
    pub fn starting(prefix: &str) -> Self {
        Self {
            test: Test::Glob {
                pieces: prefix
                    .chars()
                    .map(Piece::Char)
                    .chain([Piece::Any])
                    .collect(),
                case_insensitive: false,
            },
            prefix: prefix.to_owned(),
        }
    }

    /// The terms that are `start` and one more letter.
    pub(super) fn one_longer(start: &str) -> Self {
        let letters = start.chars().map(Piece::Char);
        Self {
            test: Test::Glob {
                pieces: letters.chain([Piece::One]).collect(),
                case_insensitive: false,
            },
            prefix: start.to_owned(),
        }
    }

    /// The terms between two texts, compared by bytes as OpenSearch compares terms.
    #[must_use]
    pub fn between(lower: Bound<String>, upper: Bound<String>) -> Self {
        Self::anywhere(Test::Between(lower, upper))
    }

    /// A matcher of terms that may start with anything.
    fn anywhere(test: Test) -> Self {
        Self {
            test,
            prefix: String::new(),
        }
    }

    /// Where in a sorted dictionary the matching terms start.
    pub(super) fn first(&self) -> &[u8] {
        match &self.test {
            Test::Between(Bound::Included(lower) | Bound::Excluded(lower), _) => lower.as_bytes(),
            _ => self.prefix.as_bytes(),
        }
    }

    /// Whether no term from `term` on matches, a term at or after [`Self::first`].
    pub(super) fn is_past(&self, term: &[u8]) -> bool {
        match &self.test {
            Test::Between(_, Bound::Included(upper) | Bound::Excluded(upper)) => {
                term > upper.as_bytes()
            }
            _ => !term.starts_with(self.prefix.as_bytes()),
        }
    }

    /// Whether the term `bytes` matches.
    pub(super) fn matches_bytes(&self, bytes: &[u8]) -> bool {
        match &self.test {
            Test::Literal(Shape::Exact, literal) => bytes == literal.as_bytes(),
            Test::Literal(Shape::ExactAnyCase, literal) => {
                bytes.eq_ignore_ascii_case(literal.as_bytes())
            }
            Test::Literal(Shape::Suffix, literal) => bytes.ends_with(literal.as_bytes()),
            Test::Literal(Shape::Contains, literal) => {
                let literal = literal.as_bytes();
                literal.is_empty() || bytes.windows(literal.len()).any(|window| window == literal)
            }
            Test::Glob {
                pieces,
                case_insensitive,
            } => walk(pieces, *case_insensitive, &String::from_utf8_lossy(bytes)),
            Test::Regex(regex) => regex.is_match(&String::from_utf8_lossy(bytes)),
            Test::Between(lower, upper) => {
                let (lower, upper) = (lower.as_ref(), upper.as_ref());
                (lower.map(String::as_bytes), upper.map(String::as_bytes)).contains(bytes)
            }
        }
    }

    /// What every matching term starts with.
    #[must_use]
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// Whether `text` matches.
    #[must_use]
    pub fn matches(&self, text: &str) -> bool {
        self.matches_bytes(text.as_bytes())
    }
}

/// The elements of a wildcard pattern.
fn glob(pattern: &str, case_insensitive: bool) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        pieces.push(match c {
            '*' => Piece::Any,
            '?' => Piece::One,
            '\\' if case_insensitive => Piece::Exactly(chars.next().unwrap_or('\\')),
            '\\' => Piece::Char(chars.next().unwrap_or('\\')),
            c if case_insensitive => Piece::Char(c.to_ascii_lowercase()),
            c => Piece::Char(c),
        });
    }
    pieces
}

/// Whether `text` matches by the greedy glob walk that backs up to the last `*`: no allocation, so the scan of a large
/// term dictionary costs a few comparisons per term.
fn walk(pieces: &[Piece], case_insensitive: bool, text: &str) -> bool {
    let fold = |c: char| {
        if case_insensitive {
            c.to_ascii_lowercase()
        } else {
            c
        }
    };
    let next = |at: usize| text.get(at..).and_then(|rest| rest.chars().next());
    let (mut piece, mut at) = (0, 0);
    // After a `*`: the piece after it, and where in the text it is tried next.
    let mut star: Option<(usize, usize)> = None;
    loop {
        match pieces.get(piece) {
            Some(Piece::Any) => {
                piece += 1;
                star = Some((piece, at));
                continue;
            }
            Some(Piece::One) => {
                if let Some(c) = next(at) {
                    piece += 1;
                    at += c.len_utf8();
                    continue;
                }
            }
            Some(Piece::Char(want)) => {
                if let Some(c) = next(at).filter(|c| fold(*c) == *want) {
                    piece += 1;
                    at += c.len_utf8();
                    continue;
                }
            }
            Some(Piece::Exactly(want)) => {
                if text[at..].starts_with(*want) {
                    piece += 1;
                    at += want.len_utf8();
                    continue;
                }
            }
            None if at == text.len() => return true,
            None => {}
        }
        // A mismatch: the last `*` takes one more character, or nothing can match.
        let Some((after, from)) = star else {
            return false;
        };
        let Some(c) = next(from) else {
            return false;
        };
        star = Some((after, from + c.len_utf8()));
        piece = after;
        at = from + c.len_utf8();
    }
}

/// The literal of a pattern that is `literal`, `*literal` or `*literal*`.
fn shape(pieces: &[Piece]) -> Option<(Shape, String)> {
    let literal = |pieces: &[Piece]| -> Option<String> {
        pieces
            .iter()
            .map(|piece| match piece {
                Piece::Char(c) => Some(*c),
                _ => None,
            })
            .collect()
    };
    match pieces {
        [Piece::Any, inner @ .., Piece::Any] => Some((Shape::Contains, literal(inner)?)),
        [Piece::Any, rest @ ..] => Some((Shape::Suffix, literal(rest)?)),
        all => Some((Shape::Exact, literal(all)?)),
    }
}

#[cfg(test)]
mod tests;
