//! Which terms a [`TermPattern`] finds.

use super::{super::lucene_regex::Regex, Kind, TermPattern};

/// One element of a wildcard pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Piece {
    Char(char),
    One,
    Any,
}

/// What a term's text must look like.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matcher {
    pieces: Vec<Piece>,
    /// A regular expression, which takes the place of the pieces.
    regex: Option<Regex>,
    case_insensitive: bool,
    /// The literal the pattern reduces to, when it is `*literal`, `*literal*` or `literal`, matched on bytes without
    /// the glob walk.
    shape: Option<(Shape, String)>,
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
                c.to_lowercase().next().unwrap_or(c)
            } else {
                c
            }
        };
        let mut pieces = Vec::new();
        let mut regex = None;
        match query.kind {
            Kind::Regexp(flags) => {
                regex = Some(Regex::new(&query.value, flags, query.case_insensitive)?);
            }
            Kind::Term => pieces.extend(query.value.chars().map(Piece::Char)),
            Kind::Prefix => {
                pieces.extend(query.value.chars().map(|c| Piece::Char(fold(c))));
                pieces.push(Piece::Any);
            }
            Kind::Wildcard => {
                let mut chars = query.value.chars();
                while let Some(c) = chars.next() {
                    pieces.push(match c {
                        '*' => Piece::Any,
                        '?' => Piece::One,
                        '\\' => Piece::Char(fold(chars.next().unwrap_or('\\'))),
                        c => Piece::Char(fold(c)),
                    });
                }
            }
        }
        let shape = match query.kind {
            Kind::Term if query.case_insensitive => {
                Some((Shape::ExactAnyCase, query.value.clone()))
            }
            Kind::Regexp(_) => None,
            _ if query.case_insensitive => None,
            _ => shape(&pieces),
        };
        Ok(Self {
            pieces,
            regex,
            case_insensitive: query.case_insensitive,
            shape,
        })
    }

    /// The literal text every matching term starts with, to narrow the scan; none when case does not matter.
    pub(super) fn literal_prefix(&self) -> String {
        if self.case_insensitive || self.regex.is_some() {
            return String::new();
        }
        self.pieces
            .iter()
            .map_while(|piece| match piece {
                Piece::Char(c) => Some(*c),
                _ => None,
            })
            .collect()
    }

    /// Whether the term `bytes` matches.
    pub(super) fn matches_bytes(&self, bytes: &[u8]) -> bool {
        match &self.shape {
            Some((Shape::Exact, literal)) => bytes == literal.as_bytes(),
            Some((Shape::ExactAnyCase, literal)) => bytes.eq_ignore_ascii_case(literal.as_bytes()),
            Some((Shape::Suffix, literal)) => bytes.ends_with(literal.as_bytes()),
            Some((Shape::Contains, literal)) => {
                let literal = literal.as_bytes();
                literal.is_empty() || bytes.windows(literal.len()).any(|window| window == literal)
            }
            None => self.walk(&String::from_utf8_lossy(bytes)),
        }
    }

    /// Whether `text` matches.
    #[must_use]
    pub fn matches(&self, text: &str) -> bool {
        self.matches_bytes(text.as_bytes())
    }

    /// Whether `text` matches the regular expression, or else by the greedy glob walk that backs up to the last `*`: no allocation, so the scan of
    /// a large term dictionary costs a few comparisons per term.
    fn walk(&self, text: &str) -> bool {
        if let Some(regex) = &self.regex {
            return regex.is_match(text);
        }
        let fold = |c: char| {
            if self.case_insensitive {
                c.to_lowercase().next().unwrap_or(c)
            } else {
                c
            }
        };
        let next = |at: usize| text.get(at..).and_then(|rest| rest.chars().next());
        let (mut piece, mut at) = (0, 0);
        // After a `*`: the piece after it, and where in the text it is tried next.
        let mut star: Option<(usize, usize)> = None;
        loop {
            match self.pieces.get(piece) {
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
