//! A rule's `condition`: which parts of its detection a document has to be like, such as `selection and not 1 of
//! filter_*`.

use crate::{Refused, expr::Expr};

/// How deep parentheses and `not` go.
const DEEPEST: usize = 50;

/// The parts of a detection by their names.
pub type Parts = [(String, Expr)];

fn unfit(reason: impl Into<String>) -> Refused {
    Refused::of("SigmaConditionError", reason)
}

/// Reads `written`, which joins some of `parts`.
///
/// # Errors
///
/// It cannot be read, names a part that is not there, or counts documents.
pub fn parse(written: &str, parts: &Parts) -> Result<Expr, Refused> {
    if written.contains('|') {
        return Err(unfit(format!(
            "The condition [{written}] is not supported by Edgewit: it counts documents, and a rule there is about one \
             document at a time"
        )));
    }
    let spaced = written.replace('(', " ( ").replace(')', " ) ");
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let mut reader = Reader {
        words: &words,
        parts,
    };
    let read = reader.either(DEEPEST)?;
    match reader.words.first() {
        None => read,
        Some(_) => None,
    }
    .ok_or_else(|| unfit(format!("The condition [{written}] cannot be read")))
}

struct Reader<'a> {
    words: &'a [&'a str],
    parts: &'a Parts,
}

/// What was read; `None` when it is no condition.
type Read = Result<Option<Expr>, Refused>;

impl<'a> Reader<'a> {
    fn next(&mut self) -> Option<&'a str> {
        let (word, rest) = self.words.split_first()?;
        self.words = rest;
        Some(word)
    }

    fn take(&mut self, word: &str) -> bool {
        let is_it = self.words.first() == Some(&word);
        if is_it {
            self.next();
        }
        is_it
    }

    fn either(&mut self, depth: usize) -> Read {
        self.joined(depth, "or", Self::both, Expr::Any)
    }

    fn both(&mut self, depth: usize) -> Read {
        self.joined(depth, "and", Self::one, Expr::All)
    }

    /// What `read` reads, once or with `word` between.
    fn joined(
        &mut self,
        depth: usize,
        word: &str,
        read: fn(&mut Self, usize) -> Read,
        join: fn(Vec<Expr>) -> Expr,
    ) -> Read {
        let Some(first) = read(self, depth)? else {
            return Ok(None);
        };
        if self.words.first() != Some(&word) {
            return Ok(Some(first));
        }
        let mut all = vec![first];
        while self.take(word) {
            let Some(next) = read(self, depth)? else {
                return Ok(None);
            };
            all.push(next);
        }
        Ok(Some(join(all)))
    }

    fn one(&mut self, depth: usize) -> Read {
        let depth = depth
            .checked_sub(1)
            .ok_or_else(|| unfit("The condition is too deep"))?;
        let Some(word) = self.next() else {
            return Ok(None);
        };
        match word {
            "not" => {
                let part = self.one(depth)?;
                Ok(part.map(|part| Expr::Not(Box::new(part))))
            }
            "(" => {
                let inner = self.either(depth)?;
                Ok(inner.filter(|_| self.take(")")))
            }
            "1" | "any" | "all" if self.take("of") => {
                let Some(pattern) = self.next() else {
                    return Ok(None);
                };
                let found = self.like(pattern)?;
                Ok(Some(if word == "all" {
                    Expr::All(found)
                } else {
                    Expr::Any(found)
                }))
            }
            name => {
                let found = self.parts.iter().find(|(known, _)| known == name);
                let missing = || unfit(format!("Detection '{name}' not defined in detections"));
                found
                    .map(|(_, part)| Some(part.clone()))
                    .ok_or_else(missing)
            }
        }
    }

    /// The parts with names like `pattern`; `them` is all.
    fn like(&self, pattern: &str) -> Result<Vec<Expr>, Refused> {
        let pattern = if pattern == "them" { "*" } else { pattern };
        let names = crate::text::Pattern::parse(pattern);
        let found = self.parts.iter().filter(|(name, _)| names.matches(name));
        let found: Vec<Expr> = found.map(|(_, part)| part.clone()).collect();
        if found.is_empty() {
            return Err(unfit(format!(
                "Detection '{pattern}' not defined in detections"
            )));
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests;
