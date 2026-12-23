//! Normalizers: what a `keyword` field does to each of its values, such as lowercasing them, before it is indexed and
//! before a query looks for it (OpenSearch's `CustomNormalizerProvider`).
//! <https://docs.opensearch.org/3.10/analyzers/normalizers/>

use std::sync::LazyLock;

use super::{
    Analyzer,
    chain::{Chain, Component},
    filter::{Filter, Lowercase},
    params::Params,
    registry::Analyzers,
    tokenizer::Tokenizer,
};
use crate::error::IndexError;

/// OpenSearch's own normalizer, by name and by type.
pub const LOWERCASE: &str = "lowercase";

/// The most characters of a word that Lucene's `WhitespaceTokenizer` keeps together.
const LONGEST_WORD: usize = 255;

/// Changes a text and keeps it whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Normalizer {
    whole: Analyzer,
    words: Analyzer,
}

impl Normalizer {
    /// The one OpenSearch has. It does not split the text of a query either.
    #[must_use]
    pub fn lowercase() -> &'static Self {
        static LOWER: LazyLock<Normalizer> = LazyLock::new(|| {
            let chain = Chain {
                char_filters: Vec::new(),
                tokenizer: Component::new("keyword", Tokenizer::Keyword),
                filters: vec![Component::new(LOWERCASE, Filter::Lowercase(Lowercase::Any))],
            };
            let whole = Analyzer::new(LOWERCASE, chain, None).with_gap(0);
            Normalizer {
                words: whole.clone(),
                whole,
            }
        });
        &LOWER
    }

    /// The normalizer that `params` define as `name`, from the filters of `analyzers`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a type it does not have, a tokenizer, and a filter that does not
    /// exist or does more than change letters.
    pub fn define(name: &str, params: &Params, analyzers: &Analyzers) -> Result<Self, IndexError> {
        match params.string("type").as_deref() {
            None | Some("custom") => {}
            Some(LOWERCASE) => return Ok(Self::lowercase().clone()),
            Some(kind) => {
                return Err(IndexError::illegal_argument(format!(
                    "Unknown normalizer type [{kind}] for [{name}]"
                )));
            }
        }
        let refused = |what: String| {
            IndexError::illegal_argument(format!("Custom normalizer [{name}] {what}"))
        };
        if params.has("tokenizer") {
            return Err(refused("cannot configure a tokenizer".to_owned()));
        }
        let mut chain = Chain {
            char_filters: Vec::new(),
            tokenizer: Component::new("keyword", Tokenizer::Keyword),
            filters: Vec::new(),
        };
        for wanted in params.list("char_filter").unwrap_or_default() {
            let filter = analyzers.char_filter(&wanted)?.ok_or_else(|| {
                refused(format!("failed to find char_filter under name [{wanted}]"))
            })?;
            if !filter.normalizes() {
                return Err(refused(format!("may not use char filter [{wanted}]")));
            }
            chain.char_filters.push(Component::new(wanted, filter));
        }
        for wanted in params.list("filter").unwrap_or_default() {
            let filter = analyzers.filter(&wanted)?.ok_or_else(|| {
                IndexError::illegal_argument(format!(
                    "Custom Analyzer [{name}] failed to find filter under name [{wanted}]"
                ))
            })?;
            // One that needs the rest of the chain, such as synonyms, makes other words.
            let filter = filter
                .finish(&wanted, &chain, analyzers, true)
                .ok()
                .filter(Filter::normalizes)
                .ok_or_else(|| refused(format!("may not use filter [{wanted}]")))?;
            chain.filters.push(Component::new(wanted, filter));
        }
        let words = Chain {
            tokenizer: Component::new("whitespace", Tokenizer::Whitespace(LONGEST_WORD)),
            ..chain.clone()
        };
        Ok(Self {
            whole: Analyzer::custom(name, chain, 0),
            words: Analyzer::custom(name, words, 0),
        })
    }

    /// `text` as the field indexes it.
    #[must_use]
    pub fn normalize(&self, text: &str) -> String {
        self.whole.normalize(text)
    }

    /// The analyzer that keeps a text whole.
    #[must_use]
    pub fn whole(&self) -> &Analyzer {
        &self.whole
    }

    /// The analyzer that splits it on whitespace, for a field with `split_queries_on_whitespace`.
    #[must_use]
    pub fn words(&self) -> &Analyzer {
        &self.words
    }
}

#[cfg(test)]
mod tests;
