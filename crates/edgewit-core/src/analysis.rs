//! Analyzers, which turn text into tokens with positions (spec §5 M8, ADR 0011, ADR 0140): Lucene's built-in ones, and the
//! ones that an index defines from char filters, a tokenizer and token filters.

use std::sync::{Arc, LazyLock};

use chain::Chain;
use edgewit_wordpiece::bert::Vocabulary;
use kept::Kept;
pub use token::Token;

use crate::error::{ErrorKind, IndexError};

pub mod budget;
pub mod builtin;
pub mod chain;
pub mod char_filter;
pub mod definitions;
pub mod dictionaries;
pub mod differences;
pub mod files;
pub mod filter;
pub mod kept;
pub mod language;
pub mod normalizer;
pub mod offsets;
pub mod params;
mod porter;
mod refusal;
pub mod registry;
pub mod request;
pub mod run;
mod stemmer;
mod stop_words;
mod token;
pub mod tokenizer;

/// Lucene's `MAX_TERM_LENGTH`: the longest term it indexes, in bytes.
pub const MAX_TERM_BYTES: usize = 32_766;

/// Lucene's `IndexWriter.MAX_POSITION`.
const MAX_POSITION: u32 = 2_147_483_519;

/// Lucene's `position_increment_gap` of an analyzer in an index: the positions between two texts of one field.
pub const POSITION_GAP: i32 = 100;

/// Why a text cannot be indexed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TooLong {
    /// This token has more than [`MAX_TERM_BYTES`].
    Term(String),
    /// All its tokens take more than [`budget::MAX_BYTES`].
    Tokens,
    /// A filter cannot read it.
    Refused(Box<IndexError>),
}

/// An analyzer, which is cheap to clone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Analyzer(Arc<Built>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Built {
    name: String,
    chain: Chain,
    /// What a pattern goes through, when it is not `chain`.
    patterns: Option<Chain>,
    /// Built from components that the index names, which `_analyze` shows one by one.
    custom: bool,
    gap: i32,
    /// What an index keeps of its tokens.
    kept: Kept,
    /// Whether it keeps each word of a document once.
    once: bool,
}

impl Analyzer {
    /// Refuses the analyzer for `mode`, `index time` or `all`, when only searches can use some of its filters.
    ///
    /// # Errors
    ///
    /// OpenSearch's `mapper_exception` naming those filters.
    pub fn check_mode(&self, mode: &str) -> Result<(), IndexError> {
        let filters = &self.0.chain.filters;
        let refused: Vec<&str> = filters
            .iter()
            .filter(|filter| filter.part.is_updateable())
            .map(|filter| filter.name.as_str())
            .collect();
        if refused.is_empty() {
            return Ok(());
        }
        Err(IndexError::of(
            ErrorKind::MapperException,
            format!(
                "analyzer [{}] contains filters [{}] that are not allowed to run in {mode} mode.",
                self.name(),
                refused.join(", ")
            ),
        ))
    }

    /// Whether a filter of it reads its file again when it is told to.
    #[must_use]
    pub fn is_updateable(&self) -> bool {
        let filters = &self.0.chain.filters;
        filters.iter().any(|filter| filter.part.is_updateable())
    }

    /// A built-in analyzer, under the name an index gives it.
    #[must_use]
    pub fn new(name: &str, chain: Chain, patterns: Option<Chain>) -> Self {
        Self(Arc::new(Built {
            name: name.to_owned(),
            chain,
            patterns,
            custom: false,
            gap: POSITION_GAP,
            kept: Kept::Words,
            once: false,
        }))
    }

    /// An analyzer from components, which has `gap` positions between two values of a field.
    #[must_use]
    pub fn custom(name: &str, chain: Chain, gap: i32) -> Self {
        Self(Arc::new(Built {
            name: name.to_owned(),
            chain,
            patterns: None,
            custom: true,
            gap,
            kept: Kept::Words,
            once: false,
        }))
    }

    /// This analyzer with `gap` positions between two values of a field.
    #[must_use]
    pub fn with_gap(&self, gap: i32) -> Self {
        Self(Arc::new(Built {
            gap,
            ..Built::clone(&self.0)
        }))
    }

    /// This analyzer for an index that keeps `kept` of its tokens, and with `once` each word of a document once.
    #[must_use]
    pub fn keeping(&self, kept: Kept, once: bool) -> Self {
        Self(Arc::new(Built {
            kept,
            once,
            ..Built::clone(&self.0)
        }))
    }

    /// What an index keeps of its tokens.
    #[must_use]
    pub fn kept(&self) -> Kept {
        self.0.kept
    }

    /// This analyzer for an index that keeps each word of a document once.
    #[must_use]
    pub fn once(&self) -> Self {
        self.keeping(self.0.kept, true)
    }

    /// Whether an index keeps each word of a document once.
    #[must_use]
    pub fn keeps_once(&self) -> bool {
        self.0.once
    }

    /// The built-in analyzer OpenSearch names `name`.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        builtin::named(name)
    }

    /// The analyzer of a text field that names none.
    #[must_use]
    pub fn standard() -> Self {
        static STANDARD: LazyLock<Analyzer> = LazyLock::new(|| {
            builtin::named("standard").unwrap_or_else(|| {
                let chain = Chain {
                    char_filters: Vec::new(),
                    tokenizer: chain::Component::new("", tokenizer::Tokenizer::Keyword),
                    filters: Vec::new(),
                };
                Analyzer::new("standard", chain, None)
            })
        });
        STANDARD.clone()
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// The model whose pieces its tokens are.
    #[must_use]
    pub fn vocabulary(&self) -> Option<Vocabulary> {
        self.0.chain.tokenizer.part.vocabulary()
    }

    #[must_use]
    pub fn chain(&self) -> &Chain {
        &self.0.chain
    }

    #[must_use]
    pub fn is_custom(&self) -> bool {
        self.0.custom
    }

    /// The positions between two texts.
    #[must_use]
    pub fn gap(&self) -> i32 {
        self.0.gap
    }

    /// A pattern that `query_string` looks for among this analyzer's tokens, such as `Wor*`, in their letters. It is
    /// not stemmed.
    #[must_use]
    pub fn normalize(&self, pattern: &str) -> String {
        let chain = self.0.patterns.as_ref().unwrap_or(&self.0.chain);
        chain.normalize(pattern)
    }

    /// The tokens of `text`.
    #[must_use]
    pub fn analyze(&self, text: &str) -> Vec<Token> {
        self.analyze_to_end(text).0
    }

    /// Whether `text` has no tokens, though the filters can read it.
    #[must_use]
    pub fn finds_nothing(&self, text: &str) -> bool {
        self.analyze(text).is_empty() && self.check(text).is_ok()
    }

    /// The tokens of `text`, and the first position after it, which words left out at its end have too.
    #[must_use]
    pub fn analyze_to_end(&self, text: &str) -> (Vec<Token>, u32) {
        let tokens = self.0.chain.run(text);
        (self.0.kept.of(tokens.list, tokens.end), tokens.end)
    }

    /// Whether the analyzer can put two tokens at one position, or have one span several.
    #[must_use]
    pub fn stacks(&self) -> bool {
        self.0
            .chain
            .filters
            .iter()
            .any(|filter| filter.part.stacks())
    }

    /// The tokens of the text of a query, whether queries read them by position only, whatever they span, and whether the
    /// last one ends where the analyzer stopped reading.
    #[must_use]
    pub fn analyze_query(&self, text: &str) -> (Vec<Token>, bool, bool) {
        let mut tokens = self.0.chain.run(text);
        tokens.list = self.0.kept.of(tokens.list, tokens.end);
        let ends = ends_with_word(&tokens);
        (tokens.list, tokens.flat, ends)
    }

    /// Whether the last token of `text` ends where the analyzer stopped reading, so that a longer word may start
    /// with it.
    #[must_use]
    pub fn ends_with_word(&self, text: &str) -> bool {
        self.analyze_query(text).2
    }

    /// The tokens of each value of a field, at the positions the index has them: `gap` positions are between two
    /// values, as Lucene places them.
    #[must_use]
    pub fn analyze_values<T: AsRef<str>>(&self, values: &[T]) -> Vec<Vec<Token>> {
        let mut tokens = vec![Vec::new(); values.len()];
        self.each_of_values(values, |at, token| tokens[at].push(token));
        tokens
    }

    /// Does `with` for each token of [`Self::analyze_values`] and the place of its value.
    pub fn each_of_values<T: AsRef<str>>(&self, values: &[T], mut with: impl FnMut(usize, Token)) {
        let gap = self.gap().unsigned_abs();
        let mut next = 0_u32;
        for (at, value) in values.iter().enumerate() {
            if at > 0 {
                next = next.saturating_add(gap);
            }
            let found = self.0.chain.run(value.as_ref());
            self.0.kept.each(found.list, found.end, |mut token| {
                token.position = next.saturating_add(token.position).min(MAX_POSITION);
                with(at, token);
            });
            next = next.saturating_add(found.end).min(MAX_POSITION);
        }
    }

    /// Why `text` cannot be indexed, if so.
    #[must_use]
    pub fn too_long(&self, text: &str) -> Option<TooLong> {
        if !self.0.chain.may_be_too_long(text.len()) && !self.0.chain.refuses() {
            return None;
        }
        let mut tokens = self.0.chain.run(text);
        let refused = tokens.refused.take();
        if tokens.budget.is_spent() {
            return Some(TooLong::Tokens);
        }
        let mut found = None;
        self.0.kept.each(tokens.list, tokens.end, |token| {
            if found.is_none() && token.text.len() > MAX_TERM_BYTES {
                found = Some(TooLong::Term(token.text));
            }
        });
        found.or(refused.map(|why| TooLong::Refused(Box::new(why))))
    }

    /// Reads `text` as a search does.
    ///
    /// # Errors
    ///
    /// Java's for a text that a filter cannot read.
    pub fn check(&self, text: &str) -> Result<(), IndexError> {
        if !self.0.chain.refuses() {
            return Ok(());
        }
        self.0.chain.run(text).refused.map_or(Ok(()), Err)
    }

    /// How often the index counts words of `text` that are there once: the most of one, and all of them together. `None` when no
    /// filter says so.
    #[must_use]
    pub fn frequencies(&self, text: &str) -> Option<(u32, u64)> {
        let mut filters = self.0.chain.filters.iter();
        if !filters.any(|filter| filter.part.has_frequencies()) {
            return None;
        }
        let tokens = self.analyze(text);
        let counts = || tokens.iter().map(|token| token.frequency);
        Some((counts().max().unwrap_or(1), counts().map(u64::from).sum()))
    }
}

fn ends_with_word(tokens: &token::Tokens<'_>) -> bool {
    let last = tokens.list.last();
    last.is_some_and(|last| last.end == tokens.end_offset)
}

#[cfg(test)]
mod tests;
