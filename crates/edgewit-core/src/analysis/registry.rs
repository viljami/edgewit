//! The analyzers an index can name: Lucene's built-in ones and those it defines, which may take the name of a built-in one
//! (OpenSearch's `AnalysisRegistry`).

use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock},
};

use super::{
    Analyzer, POSITION_GAP, builtin,
    chain::{Chain, Component},
    char_filter::CharFilter,
    definitions::Definitions,
    filter::Filter,
    params::{Params, not_supported},
    refusal::Refusal,
    tokenizer::Tokenizer,
};
use crate::error::IndexError;

/// The analyzer of a text field that names none.
pub const DEFAULT: &str = "default";
/// The analyzer of the queries on such a field.
pub const DEFAULT_SEARCH: &str = "default_search";
/// OpenSearch's default for `index.max_ngram_diff`.
const MAX_NGRAM_DIFFERENCE: u64 = 1;

/// Components by name; one that no analyzer can use has the reason.
type Parts<T> = BTreeMap<String, Result<T, IndexError>>;

/// What an index has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Analyzers {
    char_filters: Parts<CharFilter>,
    tokenizers: Parts<Tokenizer>,
    filters: Parts<Filter>,
    defined: BTreeMap<String, Analyzer>,
    max_ngram_difference: u64,
}

impl Default for Analyzers {
    fn default() -> Self {
        Self {
            char_filters: Parts::new(),
            tokenizers: Parts::new(),
            filters: Parts::new(),
            defined: BTreeMap::new(),
            max_ngram_difference: MAX_NGRAM_DIFFERENCE,
        }
    }
}

impl Analyzers {
    /// Those of an index that defines none.
    #[must_use]
    pub fn builtin() -> Arc<Self> {
        static BUILTIN: LazyLock<Arc<Analyzers>> = LazyLock::new(Arc::default);
        Arc::clone(&BUILTIN)
    }

    /// Builds what `definitions` define, in an index with this `index.max_ngram_diff`.
    ///
    /// # Errors
    ///
    /// OpenSearch's error for a definition it refuses, or for all the analyzers that cannot be built; and Edgewit's for
    /// what only OpenSearch has.
    pub fn build(
        definitions: &Definitions,
        max_ngram_difference: Option<u64>,
    ) -> Result<Arc<Self>, IndexError> {
        if definitions.is_empty() && max_ngram_difference.is_none() {
            return Ok(Self::builtin());
        }
        if let Some(name) = definitions.components("normalizer")?.keys().next() {
            return Err(not_supported(
                &format!("the normalizer [{name}]"),
                "Edgewit has no normalizers",
            ));
        }
        let max_difference = max_ngram_difference.unwrap_or(MAX_NGRAM_DIFFERENCE);
        let mut built = Self {
            char_filters: parts(definitions, "char_filter", |name, kind, params| {
                Ok(CharFilter::define(name, kind, params)?)
            })?,
            tokenizers: parts(definitions, "tokenizer", |_, kind, params| {
                Tokenizer::define(kind, params, max_difference)
            })?,
            filters: parts(definitions, "filter", Filter::define)?,
            defined: BTreeMap::new(),
            max_ngram_difference: max_difference,
        };
        let mut failed = Vec::new();
        for (name, params) in definitions.components("analyzer")? {
            match built.define(name, &params) {
                Ok(analyzer) => _ = built.defined.insert(name.to_owned(), analyzer),
                Err(Refusal::Definition(error)) => return Err(error),
                Err(Refusal::Use(error)) => failed.push((name, error)),
            }
        }
        if !failed.is_empty() {
            return Err(cannot_build(failed));
        }
        Ok(Arc::new(built))
    }

    /// Builds what `definitions` define for an index that has them, whatever its `index.max_ngram_diff` is now.
    ///
    /// # Errors
    ///
    /// Those of [`Analyzers::build`].
    pub fn rebuild(
        definitions: &Definitions,
        max_ngram_difference: Option<u64>,
    ) -> Result<Arc<Self>, IndexError> {
        if definitions.is_empty() {
            return Self::build(definitions, max_ngram_difference);
        }
        let mut built = Self::build(definitions, Some(u64::MAX))?;
        Arc::make_mut(&mut built).max_ngram_difference =
            max_ngram_difference.unwrap_or(MAX_NGRAM_DIFFERENCE);
        Ok(built)
    }

    /// The analyzer `name`.
    #[must_use]
    pub fn analyzer(&self, name: &str) -> Option<Analyzer> {
        self.defined
            .get(name)
            .cloned()
            .or_else(|| (name == DEFAULT).then(Analyzer::standard))
            .or_else(|| builtin::named(name))
    }

    /// The analyzer of a text field that names none.
    #[must_use]
    pub fn default_analyzer(&self) -> Analyzer {
        self.analyzer(DEFAULT).unwrap_or_else(Analyzer::standard)
    }

    /// The analyzer that the index defines for the queries on such a field.
    #[must_use]
    pub fn default_search(&self) -> Option<Analyzer> {
        self.defined.get(DEFAULT_SEARCH).cloned()
    }

    /// The char filter `name`; `None` when there is none.
    ///
    /// # Errors
    ///
    /// Why it cannot be used.
    pub fn char_filter(&self, name: &str) -> Result<Option<CharFilter>, IndexError> {
        match self.char_filters.get(name) {
            Some(found) => found.clone().map(Some),
            None => Ok(CharFilter::named(name)),
        }
    }

    /// The tokenizer `name`; `None` when there is none.
    ///
    /// # Errors
    ///
    /// Why it cannot be used.
    pub fn tokenizer(&self, name: &str) -> Result<Option<Tokenizer>, IndexError> {
        match self.tokenizers.get(name) {
            Some(found) => found.clone().map(Some),
            None => Tokenizer::named(name).map_err(Refusal::into_error),
        }
    }

    /// The token filter `name`; `None` when there is none.
    ///
    /// # Errors
    ///
    /// Why it cannot be used.
    pub fn filter(&self, name: &str) -> Result<Option<Filter>, IndexError> {
        match self.filters.get(name) {
            Some(found) => found.clone().map(Some),
            None => Filter::named(name).map_err(Refusal::into_error),
        }
    }

    /// The index's `max_ngram_diff`.
    #[must_use]
    pub fn max_ngram_difference(&self) -> u64 {
        self.max_ngram_difference
    }

    /// The analyzer that `params` define as `name`.
    fn define(&self, name: &str, params: &Params) -> Result<Analyzer, Refusal> {
        if name.starts_with('_') {
            return Err(IndexError::illegal_argument(format!(
                "analyzer name must not start with '_'. got \"{name}\""
            ))
            .into());
        }
        if name == "default_index" {
            return Err(IndexError::illegal_argument(
                "setting [index.analysis.analyzer.default_index] is not supported anymore, use \
                 [index.analysis.analyzer.default] instead",
            )
            .into());
        }
        match params.string("type").as_deref() {
            Some("custom") => self.custom(name, params),
            None if params.has("tokenizer") => self.custom(name, params),
            None => Err(IndexError::illegal_argument(format!(
                "analyzer [{name}] must specify either an analyzer type, or a tokenizer"
            ))
            .into()),
            Some(kind) => builtin::define(name, kind, params)?.ok_or_else(|| {
                IndexError::illegal_argument(format!("Unknown analyzer type [{kind}] for [{name}]"))
                    .into()
            }),
        }
    }

    /// An analyzer from the components that `params` name.
    fn custom(&self, name: &str, params: &Params) -> Result<Analyzer, Refusal> {
        let missing = |what: &str, wanted: &str| {
            Refusal::on_use(format!(
                "Custom Analyzer [{name}] failed to find {what} under name [{wanted}]"
            ))
        };
        let wanted = params.string("tokenizer").ok_or_else(|| {
            Refusal::on_use(format!(
                "Custom Analyzer [{name}] must be configured with a tokenizer"
            ))
        })?;
        let tokenizer = self
            .tokenizer(&wanted)
            .map_err(Refusal::Use)?
            .ok_or_else(|| missing("tokenizer", &wanted))?;
        let mut chain = Chain {
            char_filters: Vec::new(),
            tokenizer: Component::new(wanted, tokenizer),
            filters: Vec::new(),
        };
        for wanted in params.list("char_filter").unwrap_or_default() {
            let filter = self
                .char_filter(&wanted)
                .map_err(Refusal::Use)?
                .ok_or_else(|| missing("char_filter", &wanted))?;
            chain.char_filters.push(Component::new(wanted, filter));
        }
        for wanted in params.list("filter").unwrap_or_default() {
            let filter = self
                .filter(&wanted)
                .map_err(Refusal::Use)?
                .ok_or_else(|| missing("filter", &wanted))?;
            chain.filters.push(Component::new(wanted, filter));
        }
        let gap = params
            .int("position_increment_gap")
            .map_err(Refusal::Use)?
            .unwrap_or(POSITION_GAP);
        if gap < 0 {
            return Err(IndexError::illegal_argument(format!(
                "[position_increment_gap] of [{name}] must be 0 or more in Edgewit, got [{gap}]"
            ))
            .into());
        }
        Ok(Analyzer::custom(name, chain, gap))
    }
}

/// The components that `definitions` have under `group`, each made by `define` from its name, type and settings.
fn parts<T>(
    definitions: &Definitions,
    group: &str,
    define: impl Fn(&str, &str, &Params) -> Result<Option<T>, Refusal>,
) -> Result<Parts<T>, IndexError> {
    let mut parts = Parts::new();
    for (name, params) in definitions.components(group)? {
        // OpenSearch's words, whatever the component is.
        let kind = params.string("type").ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "{group} [{name}] must specify either an analyzer type, or a tokenizer"
            ))
        })?;
        let part = match define(name, &kind, &params) {
            Ok(Some(part)) => Ok(part),
            Ok(None) => {
                return Err(IndexError::illegal_argument(format!(
                    "Unknown {group} type [{kind}] for [{name}]"
                )));
            }
            Err(Refusal::Definition(error)) => return Err(error),
            Err(Refusal::Use(error)) => Err(error),
        };
        parts.insert(name.to_owned(), part);
    }
    Ok(parts)
}

/// OpenSearch's error for analyzers that cannot be built: each with its reason as a suppressed exception.
fn cannot_build(failed: Vec<(&str, IndexError)>) -> IndexError {
    let names: Vec<&str> = failed.iter().map(|(name, _)| *name).collect();
    let error =
        IndexError::illegal_argument(format!("Failed to build analyzers: [{}]", names.join(", ")));
    error.suppressing(
        failed
            .into_iter()
            .map(|(name, cause)| {
                IndexError::illegal_argument(format!("[{name}] {}", cause.reason))
                    .with_caused_by(cause)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests;
