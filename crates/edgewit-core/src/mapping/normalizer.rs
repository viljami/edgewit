//! What a `keyword` field does to its values and to the text of queries on it: `normalizer` and
//! `split_queries_on_whitespace` (ADR 0155).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/keyword/>

use serde_json::Value;

use super::{Mappings, Options};
use crate::{
    analysis::{Analyzer, normalizer::Normalizer, params},
    error::IndexError,
};

const NORMALIZER: &str = "normalizer";
const SPLIT: &str = "split_queries_on_whitespace";
/// The name that stands for no normalizer.
const DEFAULT: &str = "default";

/// Reads `param` of the `keyword` field `name` at `path` into `options`; `false` for a parameter that is not one of these.
///
/// # Errors
///
/// OpenSearch's `mapper_parsing_exception` for `null`, and `illegal_argument_exception` for a flag that is neither `true`
/// nor `false`.
pub(super) fn set(
    options: &mut Options,
    path: &str,
    name: &str,
    param: &str,
    value: &Value,
) -> Result<bool, IndexError> {
    if ![NORMALIZER, SPLIT].contains(&param) {
        return Ok(false);
    }
    if value.is_null() {
        return Err(IndexError::mapper_parsing(format!(
            "[{param}] on mapper [{name}] of type [keyword] must not have a [null] value"
        )));
    }
    let given = params::text(value);
    let stored = match (param, given.as_str()) {
        (NORMALIZER, DEFAULT) | (SPLIT, "false") => return Ok(true),
        (SPLIT, "true") => Value::Bool(true),
        (SPLIT, _) => {
            return Err(IndexError::illegal_argument(format!(
                "Failed to parse value [{given}] as only [true] or [false] are allowed."
            )));
        }
        _ => given.into(),
    };
    let options = options.entry(path.to_owned()).or_default();
    options.insert(param.to_owned(), stored);
    Ok(true)
}

/// The name of the normalizer that `options` give the field at `path`, as OpenSearch's errors show it.
pub(super) fn name_of<'a>(options: &'a Options, path: &str) -> &'a str {
    named(options, path).unwrap_or(DEFAULT)
}

fn named<'a>(options: &'a Options, path: &str) -> Option<&'a str> {
    options.get(path)?.get(NORMALIZER)?.as_str()
}

/// Forgets what an update of the field at `path` that does not mention it sets back.
pub(super) fn reset(options: &mut Options, path: &str) {
    if let Some(options) = options.get_mut(path) {
        options.remove(SPLIT);
    }
}

impl Mappings {
    /// Checks that the index has each normalizer that `options` give a field.
    ///
    /// # Errors
    ///
    /// OpenSearch's `mapper_parsing_exception` for one it does not have.
    pub(super) fn check_normalizers(&self, options: &Options) -> Result<(), IndexError> {
        for path in options.keys() {
            if let Some(name) = named(options, path)
                && self.analyzers.normalizer(name).is_none()
            {
                let field = path.rsplit('.').next().unwrap_or(path);
                return Err(IndexError::mapper_parsing(format!(
                    "normalizer [{name}] not found for field [{field}]"
                )));
            }
        }
        Ok(())
    }

    /// The normalizer of the field at `path`.
    #[must_use]
    pub fn normalizer(&self, path: &str) -> Option<&Normalizer> {
        self.analyzers.normalizer(named(&self.options, path)?)
    }

    /// `text` as the field at `path` has it in its index.
    #[must_use]
    pub fn normalize(&self, path: &str, text: String) -> String {
        match self.normalizer(path) {
            Some(normalizer) => normalizer.normalize(&text),
            None => text,
        }
    }

    /// The analyzer for the text of a query on the `keyword` field at `path`; `None` when it is looked for as it is.
    #[must_use]
    pub fn keyword_analyzer(&self, path: &str) -> Option<Analyzer> {
        let splits = self
            .options
            .get(path)
            .is_some_and(|options| options.contains_key(SPLIT));
        match self.normalizer(path) {
            Some(normalizer) if splits => Some(normalizer.words().clone()),
            Some(normalizer) => Some(normalizer.whole().clone()),
            None if splits => Analyzer::named("whitespace"),
            None => None,
        }
    }
}

#[cfg(test)]
mod tests;
