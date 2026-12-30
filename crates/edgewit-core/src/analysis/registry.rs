//! The analyzers and normalizers an index can name: the built-in ones and those it defines, which may take the name of a
//! built-in one (OpenSearch's `AnalysisRegistry`).

use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock},
};

use super::{
    Analyzer, POSITION_GAP, builtin,
    chain::{Chain, Component},
    char_filter::CharFilter,
    definitions::Definitions,
    differences::Differences,
    filter::defined::Defined,
    normalizer::{LOWERCASE, Normalizer},
    params::Params,
    refusal::Refusal,
    tokenizer::Tokenizer,
};
use crate::error::{ErrorKind, IndexError};

/// The analyzer of a text field that names none.
pub const DEFAULT: &str = "default";
/// The analyzer of the queries on such a field.
pub const DEFAULT_SEARCH: &str = "default_search";
/// The analyzer of the phrases of such queries.
pub const DEFAULT_SEARCH_QUOTED: &str = "default_search_quoted";

/// Components by name; one that no analyzer can use has the reason.
type Parts<T> = BTreeMap<String, Result<T, IndexError>>;

/// What an index has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Analyzers {
    char_filters: Parts<CharFilter>,
    tokenizers: Parts<Tokenizer>,
    filters: Parts<Defined>,
    defined: BTreeMap<String, Analyzer>,
    normalizers: BTreeMap<String, Normalizer>,
    differences: Differences,
    /// Why the files that they read count as empty: for an index that exists, no shard of which can be open then.
    unread: Option<IndexError>,
}

impl Analyzers {
    /// Those of an index that defines none.
    #[must_use]
    pub fn builtin() -> Arc<Self> {
        static BUILTIN: LazyLock<Arc<Analyzers>> = LazyLock::new(Arc::default);
        Arc::clone(&BUILTIN)
    }

    /// Whether an analyzer that the index defines cannot read some texts.
    #[must_use]
    pub fn refuses(&self) -> bool {
        self.defined
            .values()
            .any(|analyzer| analyzer.chain().refuses())
    }

    /// Builds what `definitions` define, in an index with these limits.
    ///
    /// # Errors
    ///
    /// OpenSearch's error for a definition it refuses, or for all the analyzers that cannot be built; and Edgewit's for
    /// what only OpenSearch has.
    pub fn build(
        definitions: &Definitions,
        differences: Differences,
    ) -> Result<Arc<Self>, IndexError> {
        if definitions.is_empty() && differences.is_default() {
            return Ok(Self::builtin());
        }
        let mut built = Self {
            char_filters: parts(definitions, "char_filter", |name, kind, params| {
                Ok(CharFilter::define(name, kind, params)?)
            })?,
            tokenizers: parts(definitions, "tokenizer", |_, kind, params| {
                Tokenizer::define(kind, params, differences.ngrams())
            })?,
            filters: parts(definitions, "filter", |name, kind, params| {
                let params = definitions.with_rules(kind, params)?;
                Defined::define(name, kind, &params, &differences)
            })?,
            defined: BTreeMap::new(),
            normalizers: BTreeMap::new(),
            differences,
            unread: None,
        };
        let mut failed = Vec::new();
        for (name, params) in order(definitions)? {
            match built.define(name, &params) {
                Ok(analyzer) => _ = built.defined.insert(name.to_owned(), analyzer),
                Err(Refusal::Definition(error)) => return Err(error),
                Err(refusal) => failed.push((name, refusal.into_error())),
            }
        }
        for (name, params) in definitions.components("normalizer")? {
            let normalizer = Normalizer::define(name, &params, &built)?;
            built.normalizers.insert(name.to_owned(), normalizer);
        }
        // As OpenSearch, which checks this one before it tells what cannot be built.
        if let Some(default) = built.defined.get(DEFAULT) {
            default.check_mode("all")?;
        }
        if !failed.is_empty() {
            return Err(cannot_build(failed));
        }
        Ok(Arc::new(built))
    }

    /// Builds what `definitions` define for an index that has them, whatever its limits are now: `stored`
    /// are those that its definitions keep. Files that are gone, or have changed to what cannot be read, are for
    /// [`Self::check_files`] to tell.
    ///
    /// # Errors
    ///
    /// Those of [`Analyzers::build`] that no file causes.
    pub fn rebuild(
        definitions: &Definitions,
        differences: Differences,
        stored: Differences,
    ) -> Result<Arc<Self>, IndexError> {
        if definitions.is_empty() {
            return Self::build(definitions, differences);
        }
        let (mut built, unread) = match Self::build(definitions, stored) {
            Ok(built) => (built, None),
            Err(error) => match Self::build(&definitions.without_files(), stored) {
                Ok(built) => (built, Some(error)),
                Err(_) => return Err(error),
            },
        };
        let changed = Arc::make_mut(&mut built);
        changed.differences = differences;
        changed.unread = unread;
        Ok(built)
    }

    /// These, of which the updateable analyzers read their files again; the others stay as they are.
    ///
    /// # Errors
    ///
    /// Those of [`Self::build`], such as for a file that is gone or has a wrong rule.
    pub fn refreshed(&self, definitions: &Definitions) -> Result<Arc<Self>, IndexError> {
        let mut refreshed = self.clone();
        let mut read = Self::build(definitions, Differences::NEW_SYNONYMS)?;
        let read = std::mem::take(&mut Arc::make_mut(&mut read).defined);
        let updateable = read
            .into_iter()
            .filter(|(_, analyzer)| analyzer.is_updateable());
        refreshed.defined.extend(updateable);
        Ok(Arc::new(refreshed))
    }

    /// The names of the updateable analyzers.
    pub fn updateable(&self) -> impl Iterator<Item = &str> {
        let updateable = self.defined.iter();
        updateable
            .filter(|(_, analyzer)| analyzer.is_updateable())
            .map(|(name, _)| name.as_str())
    }

    /// These in an index with other limits, which count for new analyzers only.
    #[must_use]
    pub fn with_differences(self: &Arc<Self>, differences: Differences) -> Arc<Self> {
        let mut analyzers = Arc::clone(self);
        if differences != self.differences {
            Arc::make_mut(&mut analyzers).differences = differences;
        }
        analyzers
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

    /// The normalizer `name`.
    #[must_use]
    pub fn normalizer(&self, name: &str) -> Option<&Normalizer> {
        let own = self.normalizers.get(name);
        own.or_else(|| (name == LOWERCASE).then(Normalizer::lowercase))
    }

    /// The analyzer that a synonym filter names to read its rules: one that OpenSearch has, or with `defined` one that the
    /// index defines and that is built already.
    #[must_use]
    pub fn reader(&self, name: &str, defined: bool) -> Option<Analyzer> {
        let own = self.defined.get(name).filter(|_| defined);
        own.cloned().or_else(|| builtin::named(name))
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

    /// The analyzer that the index defines for the phrases on such a field.
    #[must_use]
    pub fn default_search_quoted(&self) -> Option<Analyzer> {
        self.defined.get(DEFAULT_SEARCH_QUOTED).cloned()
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
    pub fn filter(&self, name: &str) -> Result<Option<Defined>, IndexError> {
        match self.filters.get(name) {
            Some(found) => found.clone().map(Some),
            None => Defined::named(name).map_err(Refusal::into_error),
        }
    }

    /// Makes sure that the files were there which the analyzers read.
    ///
    /// # Errors
    ///
    /// `illegal_state_exception` with the reason as its cause.
    pub fn check_files(&self) -> Result<(), IndexError> {
        self.unread.clone().map_or(Ok(()), |cause| {
            Err(IndexError::of(
                ErrorKind::IllegalStateException,
                "the files that the analyzers of the index read are missing or have changed",
            )
            .with_caused_by(cause))
        })
    }

    /// The index's limits.
    #[must_use]
    pub fn differences(&self) -> Differences {
        self.differences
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
                .ok_or_else(|| missing("filter", &wanted))?
                .finish(&wanted, &chain, self, &[])?;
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

/// The analyzers of `definitions` in the order to build them: after those that read their synonyms, as OpenSearch's
/// `topologicalSortAnalyzers` has them.
fn order(definitions: &Definitions) -> Result<Vec<(&str, Params)>, IndexError> {
    let filters = definitions.components("filter")?;
    let mut waiting = definitions.components("analyzer")?;
    let readers: BTreeMap<&str, Vec<String>> = waiting
        .iter()
        .map(|(name, params)| {
            let used = params.list("filter").unwrap_or_default();
            let readers = used
                .iter()
                .filter_map(|filter| filters.get(filter.as_str()))
                .filter(|filter| {
                    matches!(
                        filter.string("type").as_deref(),
                        Some("synonym" | "synonym_graph")
                    )
                })
                .filter_map(|filter| filter.string("synonym_analyzer"))
                .filter(|reader| reader != name && waiting.contains_key(reader.as_str()))
                .collect();
            (*name, readers)
        })
        .collect();
    let mut order = Vec::with_capacity(waiting.len());
    while !waiting.is_empty() {
        let ready: Vec<&str> = waiting
            .keys()
            .copied()
            .filter(|name| {
                let mut readers = readers[name].iter();
                !readers.any(|reader| waiting.contains_key(reader.as_str()))
            })
            .collect();
        if ready.is_empty() {
            let names: Vec<&str> = waiting.into_keys().collect();
            return Err(IndexError::illegal_argument(format!(
                "Circular analyzer dependency detected via synonym_analyzer: [{}]",
                names.join(", ")
            )));
        }
        for name in ready {
            order.extend(waiting.remove(name).map(|params| (name, params)));
        }
    }
    Ok(order)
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
            Err(refusal) => Err(refusal.into_error()),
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
