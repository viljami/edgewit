//! The `ngram` and `edge_ngram` filters, after Lucene 10.6's `NGramTokenFilter` and `EdgeNGramTokenFilter`: pieces of a
//! word, all at its position.

use super::growth::Size;
use crate::{
    analysis::{
        params::Params,
        refusal::Refusal,
        token::{Token, Tokens},
        tokenizer::grams::lengths,
    },
    error::IndexError,
};

/// The pieces of `min` to `max` characters of each word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grams {
    pub min: usize,
    pub max: usize,
    /// Which pieces.
    pub from: From,
    /// Keeps the words that are shorter or longer too.
    pub original: bool,
}

/// Where the pieces of a word start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    Anywhere,
    Start,
    /// They end where the word ends.
    End,
}

impl Grams {
    /// The bare `edge_ngram`.
    #[must_use]
    pub fn first_letter() -> Self {
        Self {
            min: 1,
            max: 1,
            from: From::Start,
            original: false,
        }
    }

    /// `ngram`, whose lengths may differ by `max_difference`, or without one `edge_ngram`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for lengths or a side that it refuses.
    pub fn define(params: &Params, max_difference: Option<u64>) -> Result<Self, Refusal> {
        let from = if max_difference.is_some() {
            From::Anywhere
        } else {
            match params.string("side").as_deref() {
                None | Some("front") => From::Start,
                Some("back") => From::End,
                Some(side) => {
                    return Err(
                        IndexError::illegal_argument(format!("invalid side: {side}")).into(),
                    );
                }
            }
        };
        let original = params.flag("preserve_original", false)?;
        let (min, max) = lengths(params, max_difference)?;
        Ok(Self {
            min,
            max,
            from,
            original,
        })
    }

    /// What it makes of `tokens` at most.
    #[must_use]
    pub fn most(&self, tokens: Size) -> Size {
        let sizes = (self.max.min(tokens.longest) + 1).saturating_sub(self.min);
        let each = tokens.longest.min(self.max.saturating_mul(4));
        // Each piece at one side of a word ends, or starts, at a character of its own.
        let pieces = tokens.bytes.saturating_mul(match self.from {
            From::Anywhere => sizes,
            _ => 1,
        });
        let (count, bytes) = if self.original {
            (tokens.count, tokens.bytes)
        } else {
            (0, 0)
        };
        Size {
            count: pieces.saturating_add(count),
            bytes: pieces.saturating_mul(each).saturating_add(bytes),
            longest: if self.original { tokens.longest } else { each },
        }
    }

    pub fn apply(&self, tokens: &mut Tokens<'_>) {
        let (steps, _) = tokens.take();
        let mut found = Vec::new();
        // Lucene counts the words that give nothing, at the end of the text too, but not those that were gone before.
        let mut step = 0;
        'words: for (step_here, token) in steps {
            step += step_here;
            // Where each character starts, and the end.
            let mut places: Vec<usize> = token.text.char_indices().map(|(at, _)| at).collect();
            let count = places.len();
            places.push(token.text.len());
            let short = count < self.min;
            let last = self.max.min(count);
            for start in 0..self.starts(count) {
                for size in self.min..=last {
                    let (from, to) = match self.from {
                        From::End => (count - size, count),
                        _ if start + size > count => break,
                        _ => (start, start + size),
                    };
                    let text = &token.text[places[from]..places[to]];
                    if !tokens.budget.spend(text.len()) {
                        break 'words;
                    }
                    let piece = Token {
                        text: text.to_owned(),
                        ..token.clone()
                    };
                    found.push((std::mem::take(&mut step), piece));
                }
            }
            if self.original && (short || count > self.max) {
                found.push((std::mem::take(&mut step), token));
            }
        }
        tokens.put(found, step);
    }

    /// How many characters of a word of `count` a piece may start at.
    fn starts(&self, count: usize) -> usize {
        match self.from {
            From::Anywhere => (count + 1).saturating_sub(self.min),
            _ => 1,
        }
    }
}
