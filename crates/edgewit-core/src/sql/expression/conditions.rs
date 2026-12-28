//! What `LIKE` and `REGEXP` match.

use super::{Dialect, eval::Bad, value::Val};
use crate::java_regex::JavaRegex;

/// Whether `text` matches a `LIKE` pattern, in any case.
pub fn like(text: &str, pattern: &str) -> bool {
    like_exactly(&text.to_lowercase(), &pattern.to_lowercase())
}

/// Whether `text` matches a `LIKE` pattern: `%` is any run, `_` one character, and either stands for itself after a `\`.
pub fn like_exactly(text: &str, pattern: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    let mut wanted = Vec::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        wanted.push(match c {
            '%' => Wanted::Run,
            '_' => Wanted::One,
            '\\' => Wanted::This(chars.next().unwrap_or('\\')),
            other => Wanted::This(other),
        });
    }
    matches(&text, &wanted)
}

/// Whether `wanted` is all of `text`, in as many steps as the one has letters times the other.
pub fn matches(text: &[char], wanted: &[Wanted]) -> bool {
    let (mut at, mut next) = (0, 0);
    // The last run, and where the text after it starts: where to go on when what follows does not match.
    let mut run: Option<(usize, usize)> = None;
    while at < text.len() {
        match wanted.get(next) {
            Some(Wanted::Run) => {
                run = Some((next, at));
                next += 1;
            }
            Some(Wanted::One) => {
                at += 1;
                next += 1;
            }
            Some(Wanted::This(c)) if *c == text[at] => {
                at += 1;
                next += 1;
            }
            _ => {
                let Some((start, from)) = run else {
                    return false;
                };
                run = Some((start, from + 1));
                at = from + 1;
                next = start + 1;
            }
        }
    }
    wanted[next..]
        .iter()
        .all(|rest| matches!(rest, Wanted::Run))
}

/// A part of a pattern: any run of letters, any one letter, or this one.
pub enum Wanted {
    Run,
    One,
    This(char),
}

/// A `REGEXP` pattern: in SQL the whole text matches it, 1 or 0, in PPL any part of the text, true or false.
#[derive(Debug, Clone)]
pub struct Pattern {
    regex: JavaRegex,
    dialect: Dialect,
}

impl Pattern {
    /// The pattern `text` writes.
    pub fn new(text: &str, dialect: Dialect) -> Result<Self, Bad> {
        let regex = match dialect {
            Dialect::Sql => JavaRegex::whole(text),
            Dialect::Ppl => JavaRegex::new(text, ""),
        };
        match regex {
            Ok(regex) => Ok(Self { regex, dialect }),
            Err(error) => Err(Bad::of("PatternSyntaxException", error.reason)),
        }
    }

    pub fn is_met(&self, text: &str) -> Val {
        let met = self.regex.matches(text);
        match self.dialect {
            Dialect::Sql => i64::from(met).into(),
            Dialect::Ppl => met.into(),
        }
    }
}

#[cfg(test)]
mod tests;
