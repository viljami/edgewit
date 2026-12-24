//! What an index keeps of the words that an analyzer gives (ADR 0209): all of them, each one once, their pairs, or their
//! starts.

use super::token::Token;

/// What stands for a word that a filter took out, next to one that it left.
const FILLER: &str = "_";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kept {
    #[default]
    Words,
    /// Each word with the one after it, as Lucene's `FixedShingleFilter` joins them.
    Pairs,
    /// The first `min` to `max` characters of each word.
    Starts { min: usize, max: usize },
}

impl Kept {
    /// What it keeps of the words `tokens` of a text, whose first position after it is `end`.
    pub(super) fn of(self, tokens: Vec<Token>, end: u32) -> Vec<Token> {
        match self {
            Self::Words => tokens,
            Self::Pairs => pairs(&tokens, end),
            Self::Starts { min, max } => tokens
                .iter()
                .flat_map(|token| starts(token, min, max))
                .collect(),
        }
    }
}

fn starts(token: &Token, min: usize, max: usize) -> impl Iterator<Item = Token> + '_ {
    let ends = token.text.char_indices().map(|(at, c)| at + c.len_utf8());
    let ends = ends.take(max).skip(min.saturating_sub(1));
    ends.map(|end| Token {
        text: token.text[..end].to_owned(),
        ..token.clone()
    })
}

/// Each word of `tokens` with those that may come right after it. One before a gap has a filler after it.
#[must_use]
pub fn pairs(tokens: &[Token], end: u32) -> Vec<Token> {
    let last = tokens.last().map_or(0, |token| token.position);
    let mut out = Vec::new();
    for (at, first) in tokens.iter().enumerate() {
        let after = first.position.saturating_add(first.length.max(1));
        let rest = &tokens[at + 1..];
        let next = rest.iter().position(|token| token.position >= after);
        let Some(next) = next else {
            if end > last.saturating_add(1) {
                out.push(joined(first, FILLER, first.end));
            }
            continue;
        };
        let mut before = tokens[at + next].position;
        for second in &rest[next..] {
            if second.position != rest[next].position {
                break;
            }
            let word = if second.position > before.saturating_add(1) {
                FILLER
            } else {
                &second.text
            };
            out.push(joined(first, word, second.end));
            before = second.position;
        }
    }
    out
}

fn joined(first: &Token, second: &str, end: usize) -> Token {
    Token {
        text: format!("{} {second}", first.text),
        end,
        length: 1,
        ..first.clone()
    }
}

#[cfg(test)]
mod tests;
