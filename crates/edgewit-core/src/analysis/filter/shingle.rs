//! The `shingle` filter, after Lucene 10.6's `ShingleFilter`: neighbouring words as one token.

use super::growth::Size;
use crate::{
    analysis::{
        params::Params,
        refusal::Refusal,
        token::{Step, Token, Tokens},
    },
    error::IndexError,
};

const SHINGLE: &str = "shingle";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shingles {
    pub min: usize,
    pub max: usize,
    /// Which single words are tokens too.
    pub words: Singles,
    pub separator: String,
    /// What stands for a word that a filter took out.
    pub filler: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Singles {
    All,
    /// Those of a text that has too few words for a shingle.
    WhenAlone,
    None,
}

/// A word, or what stands for one.
struct Place {
    token: Token,
    filler: bool,
}

impl Shingles {
    /// The filter that `params` define; the most and the fewest words in a shingle, and one, may differ by `max_difference`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for sizes that it refuses.
    pub fn define(params: &Params, max_difference: u64) -> Result<Self, Refusal> {
        let max = params.int("max_shingle_size")?.unwrap_or(2);
        let min = params.int("min_shingle_size")?.unwrap_or(2);
        let all = params.flag("output_unigrams", true)?;
        let difference = i64::from(max) - i64::from(min) + i64::from(all);
        if u64::try_from(difference).is_ok_and(|difference| difference > max_difference) {
            return Err(IndexError::illegal_argument(format!(
                "In Shingle TokenFilter the difference between max_shingle_size and min_shingle_size (and +1 if \
                 outputting unigrams) must be less than or equal to: [{max_difference}] but was [{difference}]. This \
                 limit can be set by changing the [index.max_shingle_diff] index level setting."
            ))
            .into());
        }
        let words = if all {
            Singles::All
        } else if params.flag("output_unigrams_if_no_shingles", false)? {
            Singles::WhenAlone
        } else {
            Singles::None
        };
        let two = |size: i32, what: &str| {
            usize::try_from(size)
                .ok()
                .filter(|size| *size >= 2)
                .ok_or_else(|| Refusal::on_use(format!("{what} shingle size must be >= 2")))
        };
        let (max, min) = (two(max, "Max")?, two(min, "Min")?);
        if min > max {
            return Err(Refusal::on_use(
                "Min shingle size must be <= max shingle size",
            ));
        }
        let text =
            |name: &str, default: &str| params.string(name).unwrap_or_else(|| default.to_owned());
        Ok(Self {
            min,
            max,
            words,
            separator: text("token_separator", " "),
            filler: text("filler_token", "_"),
        })
    }

    /// What it makes of `tokens` at most.
    #[must_use]
    pub fn most(&self, tokens: Size) -> Size {
        let sizes = self.max - self.min + 2;
        let between = self
            .max
            .saturating_mul(self.separator.len() + self.filler.len());
        let count = tokens.count.saturating_add(self.max).saturating_mul(sizes);
        Size {
            count,
            // A word is in as many shingles of a size as they have words.
            bytes: tokens
                .bytes
                .saturating_mul(sizes.saturating_mul(self.max))
                .saturating_add(count.saturating_mul(between)),
            longest: tokens
                .longest
                .saturating_mul(self.max)
                .saturating_add(between),
        }
    }

    pub fn apply(&self, tokens: &mut Tokens<'_>) {
        let (steps, after) = tokens.take();
        let places = self.places(steps, after, tokens.end_offset);
        // Shingles of several sizes do not line up, so that they are no graph.
        tokens.flat |= self.words == Singles::All || self.min != self.max;
        let mut found = Vec::new();
        let mut smallest = if self.words == Singles::All {
            1
        } else {
            self.min
        };
        for start in 0..places.len() {
            let window = &places[start..places.len().min(start + self.max)];
            if self.words == Singles::WhenAlone && found.is_empty() && window.len() < self.min {
                smallest = 1;
            }
            let sizes = (smallest..=self.max)
                .filter(|size| *size == 1 || *size >= self.min)
                .filter(|size| *size <= window.len());
            let mut step = 1;
            let mut any = false;
            for size in sizes {
                if window[..size].iter().all(|place| place.filler) {
                    continue;
                }
                let token = self.shingle(&window[..size]);
                if !tokens.budget.spend(token.text.len()) {
                    return tokens.put(found, after);
                }
                found.push((std::mem::take(&mut step), token));
                any = true;
            }
            // As in Lucene, a place without a shingle ends the text.
            if !any {
                break;
            }
        }
        tokens.put(found, after);
    }

    /// The words, with a filler for each that is missing, but no more than a shingle can have.
    fn places(&self, steps: Vec<Step>, after: u32, end: usize) -> Vec<Place> {
        let missing = |step: u32| {
            usize::try_from(step)
                .unwrap_or(usize::MAX)
                .min(self.max - 1)
        };
        let mut places = Vec::with_capacity(steps.len());
        let filler = |token: Token| Place {
            token: Token {
                text: self.filler.clone(),
                end: token.start,
                ..token
            },
            filler: true,
        };
        for (step, token) in steps {
            for _ in 0..missing(step.saturating_sub(1)) {
                places.push(filler(token.clone()));
            }
            places.push(Place {
                token,
                filler: false,
            });
        }
        for _ in 0..missing(after) {
            places.push(filler(Token {
                text: String::new(),
                position: 0,
                start: end,
                end,
                kind: "word",
                length: 1,
                keyword: false,
            }));
        }
        places
    }

    fn shingle(&self, places: &[Place]) -> Token {
        let size = places.len();
        let texts: Vec<&str> = places
            .iter()
            .map(|place| place.token.text.as_str())
            .collect();
        let (first, last) = (&places[0].token, &places[size - 1].token);
        let length = if self.words == Singles::All {
            size
        } else {
            (size + 1).saturating_sub(self.min).max(1)
        };
        Token {
            text: texts.join(&self.separator),
            end: last.end.max(first.start),
            kind: if size > 1 { SHINGLE } else { first.kind },
            length: u32::try_from(length).unwrap_or(u32::MAX),
            ..first.clone()
        }
    }
}
