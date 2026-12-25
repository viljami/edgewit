//! `token_count` (ADR 0226): an `integer` that holds how many words an analyzer makes of the text it is given.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/token-count/>
//!
//! Its name and parameters are kept in the field's options, as those of `wildcard` are.

use serde_json::Value;

use super::{
    FieldType, Mappings, copies, given,
    options::{self, Options},
    values::{self, NULL},
    wildcard,
};
use crate::{
    analysis::{Analyzer, params},
    error::IndexError,
};

pub(super) const TOKEN_COUNT: &str = "token_count";
const ANALYZER: &str = "analyzer";
const GAPS: &str = "enable_position_increments";

/// Reads `param` into `options`; `false` for one that the type does not have.
///
/// # Errors
///
/// OpenSearch's for a value that it refuses.
pub(super) fn set(
    options: &mut Options,
    path: &str,
    name: &str,
    param: &str,
    value: &Value,
) -> Result<bool, IndexError> {
    let stored = match param {
        ANALYZER if value.is_null() => {
            return Err(IndexError::mapper_parsing(format!(
                "[{ANALYZER}] on mapper [{name}] of type [{TOKEN_COUNT}] must not have a [null] value"
            )));
        }
        ANALYZER => Some(params::text(value).into()),
        GAPS => (!given::flag(value)?).then_some(Value::Bool(false)),
        NULL => values::null_count(value)?,
        copies::PARAM | given::META => {
            return given::set(options, path, (name, &FieldType::Integer), param, value);
        }
        // Read and forgotten by OpenSearch.
        "boost" | "similarity" => None,
        "ignore_above" => return Ok(false),
        _ => return options::leaf_param(options, path, param, value),
    };
    if let Some(stored) = stored {
        let options = options.entry(path.to_owned()).or_default();
        options.insert(param.to_owned(), stored);
    }
    Ok(true)
}

/// Whether the field at `path` is one.
pub(super) fn is_marked(options: &Options, path: &str) -> bool {
    wildcard::marker(options, path) == Some(TOKEN_COUNT)
}

/// Checks that the field `name` at `path` was given an analyzer.
///
/// # Errors
///
/// OpenSearch's `mapper_parsing_exception`.
pub(super) fn check(options: &Options, path: &str, name: &str) -> Result<(), IndexError> {
    if !is_marked(options, path) || analyzer(options, path).is_some() {
        return Ok(());
    }
    Err(IndexError::mapper_parsing(format!(
        "Analyzer must be set for field [{name}] but wasn't."
    )))
}

/// What a change of the field at `path` keeps, as OpenSearch shows it when it would change.
pub(super) fn fixed(options: &Options, path: &str) -> Vec<(&'static str, String)> {
    if !is_marked(options, path) {
        return Vec::new();
    }
    let gaps = options
        .get(path)
        .is_none_or(|given| given.get(GAPS).is_none());
    vec![(GAPS, gaps.to_string())]
}

fn analyzer<'a>(options: &'a Options, path: &str) -> Option<&'a str> {
    options.get(path)?.get(ANALYZER)?.as_str()
}

impl Mappings {
    /// Whether the field at `path` is a `token_count`.
    #[must_use]
    pub fn counts_words(&self, path: &str) -> bool {
        is_marked(&self.options, path)
    }

    /// Checks that the index has the analyzer of each `token_count` in `options`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for one that it does not have.
    pub(super) fn check_counters(&self, options: &Options) -> Result<(), IndexError> {
        let mut counters = options.keys().filter(|path| is_marked(options, path));
        counters.try_for_each(|path| {
            let name = analyzer(options, path).unwrap_or_default();
            match self.analyzers.analyzer(name) {
                Some(_) => Ok(()),
                None => Err(IndexError::illegal_argument(format!(
                    "analyzer [{name}] has not been configured in mappings"
                ))),
            }
        })
    }

    /// What counts the words of `field`, at `path`, for a `token_count`.
    #[must_use]
    pub fn counter(&self, field: &FieldType, path: &str) -> Option<Counter> {
        if !matches!(field, FieldType::Integer) || !is_marked(&self.options, path) {
            return None;
        }
        let analyzer = self.analyzers.analyzer(analyzer(&self.options, path)?)?;
        let gaps = self.options.get(path)?.get(GAPS).is_none();
        Some(Counter { analyzer, gaps })
    }
}

/// Counts words as a `token_count` does.
#[derive(Debug)]
pub struct Counter {
    analyzer: Analyzer,
    /// Whether words that the analyzer leaves out count.
    gaps: bool,
}

impl Counter {
    /// The number of words of `value`, or why the analyzer cannot read it; none of an object.
    #[must_use]
    pub fn count(&self, value: &Value) -> Option<Result<i64, IndexError>> {
        if value.is_object() {
            return None;
        }
        let text = params::text(value);
        if let Err(why) = self.analyzer.check(&text) {
            return Some(Err(why));
        }
        let (tokens, end) = self.analyzer.analyze_to_end(&text);
        if self.gaps {
            return Some(Ok(end.into()));
        }
        let mut positions: Vec<u32> = tokens.iter().map(|token| token.position).collect();
        positions.dedup();
        i64::try_from(positions.len()).ok().map(Ok)
    }
}

#[cfg(test)]
mod tests;
