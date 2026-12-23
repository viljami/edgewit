//! Lucene's tokenizers that emit pieces of a word: `ngram`, `edge_ngram` and `path_hierarchy`.

use super::{Span, WORD, classes};
use crate::{
    analysis::{MAX_TERM_BYTES, budget::Budget, params::Params, refusal::Refusal, token::Token},
    error::IndexError,
    java_regex::JavaRegex,
};

/// Every piece of `min` to `max` characters of the runs of `chars`, or of the whole text without them; with `edge`, only
/// those at the start of each run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grams {
    min: usize,
    max: usize,
    edge: bool,
    chars: Option<JavaRegex>,
}

impl Grams {
    /// The defaults of `ngram`, or of `edge_ngram`.
    #[must_use]
    pub fn new(edge: bool) -> Self {
        Self {
            min: 1,
            max: 2,
            edge,
            chars: None,
        }
    }

    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for lengths or `token_chars` it refuses.
    pub fn define(edge: bool, params: &Params, max_difference: u64) -> Result<Self, Refusal> {
        let (min, max) = lengths(params, (!edge).then_some(max_difference))?;
        let custom = params.string("custom_token_chars");
        let chars = params
            .list("token_chars")
            .filter(|names| !names.is_empty())
            .map(|names| classes::runs_of(&names, custom.as_deref()))
            .transpose()?;
        Ok(Self {
            min,
            max,
            edge,
            chars,
        })
    }

    /// The characters in the longest piece.
    pub(super) fn max(&self) -> usize {
        self.max
    }

    /// How many pieces a text of `bytes` can have.
    pub(super) fn most(&self, bytes: usize) -> usize {
        bytes.saturating_mul(self.max.min(bytes).saturating_sub(self.min) + 1)
    }

    /// The pieces, until `budget` is spent.
    pub(super) fn spans(&self, text: &str, budget: &mut Budget) -> Vec<Span> {
        let runs: Vec<(usize, usize)> = match &self.chars {
            Some(chars) => classes::found(chars, text),
            None => vec![(0, text.len())],
        };
        let mut spans = Vec::new();
        for (from, to) in runs {
            let run = &text[from..to];
            let mut ends: Vec<usize> = run.char_indices().map(|(at, _)| from + at).collect();
            ends.push(to);
            let starts = if self.edge { 1 } else { ends.len() - 1 };
            for start in 0..starts {
                for length in self.min..=self.max.min(ends.len() - 1 - start) {
                    let (from, to) = (ends[start], ends[start + length]);
                    if !budget.spend(to - from) {
                        return spans;
                    }
                    spans.push((from, to, WORD));
                }
            }
        }
        spans
    }
}

/// `min_gram` and `max_gram` of a tokenizer or a filter, which differ by `max_difference` at most if there is one.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for lengths that it refuses. It calls a filter a tokenizer too.
pub fn lengths(params: &Params, max_difference: Option<u64>) -> Result<(usize, usize), Refusal> {
    let min = params.int("min_gram")?.unwrap_or(1);
    let max = params.int("max_gram")?.unwrap_or(2);
    let difference = i64::from(max) - i64::from(min);
    if let Some(max_difference) = max_difference
        && u64::try_from(difference).is_ok_and(|difference| difference > max_difference)
    {
        return Err(IndexError::illegal_argument(format!(
            "The difference between max_gram and min_gram in NGram Tokenizer must be less than or equal to: [{max_difference}] but \
             was [{difference}]. This limit can be set by changing the [index.max_ngram_diff] index level setting."
        ))
        .into());
    }
    match (usize::try_from(min), usize::try_from(max)) {
        (Ok(0) | Err(_), _) => Err(Refusal::on_use("minGram must be greater than zero")),
        (Ok(min), Ok(max)) if min <= max => Ok((min, max)),
        _ => Err(Refusal::on_use("minGram must not be greater than maxGram")),
    }
}

/// `path_hierarchy`: `/a/b/c` is `/a`, `/a/b` and `/a/b/c`, or with `reverse` what each part starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    delimiter: char,
    replacement: char,
    skip: usize,
    reverse: bool,
}

impl Default for Paths {
    fn default() -> Self {
        Self {
            delimiter: '/',
            replacement: '/',
            skip: 0,
            reverse: false,
        }
    }
}

impl Paths {
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a delimiter or replacement that is not one character.
    pub fn define(params: &Params) -> Result<Self, Refusal> {
        let one = |name: &str, default: char| match params.string(name) {
            None => Ok(default),
            Some(text) => {
                let mut chars = text.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) => Ok(c),
                    _ => Err(IndexError::illegal_argument(format!(
                        "{name} must be a one char value"
                    ))),
                }
            }
        };
        let delimiter = one("delimiter", '/')?;
        let skip = params.int("skip")?.unwrap_or(0);
        Ok(Self {
            delimiter,
            replacement: one("replacement", delimiter)?,
            skip: usize::try_from(skip).map_err(|_| Refusal::on_use("skip cannot be negative"))?,
            reverse: params.flag("reverse", false)?,
        })
    }

    pub(super) fn reverse(&self) -> bool {
        self.reverse
    }

    /// The parts, until `budget` is spent.
    pub(super) fn tokens(&self, text: &str, budget: &mut Budget) -> Vec<Token> {
        if text.is_empty() {
            return Vec::new();
        }
        let delimiters = text.match_indices(self.delimiter);
        let mut cuts: Vec<usize> = if self.reverse {
            let after = delimiters.map(|(at, found)| at + found.len());
            std::iter::once(0).chain(after).collect()
        } else {
            let before = delimiters.map(|(at, _)| at).filter(|at| *at > 0);
            std::iter::once(0).chain(before).collect()
        };
        if cuts.last() != Some(&text.len()) {
            cuts.push(text.len());
        }
        let parts = cuts.len() - 1;
        if self.skip >= parts {
            return Vec::new();
        }
        let spans: Vec<(usize, usize)> = if self.reverse {
            let end = cuts[parts - self.skip];
            cuts[..parts - self.skip]
                .iter()
                .map(|&start| (start, end))
                .collect()
        } else {
            let start = cuts[self.skip];
            cuts[self.skip + 1..]
                .iter()
                .map(|&end| (start, end))
                .collect()
        };
        // The index refuses a longer token, so one of those is enough: a path of many parts has far more text in its
        // tokens than the document has.
        let long = spans
            .iter()
            .filter(|(start, end)| end - start > MAX_TERM_BYTES)
            .count();
        let left_out = long.saturating_sub(1);
        let kept = spans.len() - left_out;
        (0..)
            .zip(
                spans
                    .into_iter()
                    .skip(if self.reverse { left_out } else { 0 }),
            )
            .take(kept)
            .take_while(|(_, (start, end))| budget.spend(end - start))
            .map(|(position, (start, end))| Token {
                text: text[start..end]
                    .replace(self.delimiter, self.replacement.encode_utf8(&mut [0; 4])),
                position,
                start,
                end,
                kind: WORD,
                length: 1,
                keyword: false,
            })
            .collect()
    }
}
