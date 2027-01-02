//! The processors that change the hits of a search: `rename_field`, `truncate_hits`, `collapse`, `sort`,
//! `split` and [`rerank`], and [`rag`], which has a model answer a question out of them. A
//! field is one of `_source` by its whole name, and one of `fields`.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/search-processors/>

use std::{collections::HashSet, fmt::Debug};

use fancy_regex::Regex;
use serde_json::{Map, Value, json};

mod agentic;
mod ml_inference;
mod rag;
mod rerank;

use super::{Context, original_size, unknown};
use crate::{
    error::{ErrorKind, IndexError, Thrown},
    ingest::{
        config::Config,
        java,
        processor::{
            list::{self, java_split},
            text::regex,
        },
    },
    painless::{Carried, wrong_class},
};

/// The `target_size` of a `truncate_hits` without one.
const NOT_GIVEN: i32 = i32::MIN;

/// The processor that shows how the score of a `hybrid` came to be. The search does that as it joins the scores
/// ([`crate::search::hybrid::Fusion::explains`]), so the step leaves the answer as it is.
pub(super) const EXPLANATION: &str = "hybrid_score_explanation";

#[derive(Debug)]
struct Explained;

impl Step for Explained {
    fn run(&self, _: &mut Value, _: &mut Context<'_>) -> Result<(), IndexError> {
        Ok(())
    }
}

/// One change of an answer.
pub trait Step: Debug + Send + Sync {
    /// Changes `answer`, that of a `_search`. A step that has to ask a model leaves it as it is, and runs again.
    ///
    /// # Errors
    ///
    /// The change is not possible.
    fn run(&self, answer: &mut Value, context: &mut Context<'_>) -> Result<(), IndexError>;
}

/// The step of the processor type `config.kind()`, from its own options.
pub(super) fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    Ok(match config.kind() {
        "rename_field" => Box::new(Rename {
            field: config.string("field")?,
            target: config.string("target_field")?,
            ignore_missing: config.boolean("ignore_missing", false)?,
        }),
        "truncate_hits" => {
            let size = config.int("target_size", NOT_GIVEN)?;
            let given = u64::try_from(size).ok();
            if given.is_none() && size != NOT_GIVEN {
                return Err(config.error(Some("target_size"), "[target_size] Value must be >= 0"));
            }
            let prefix = config.opt_string("context_prefix")?;
            Box::new(Truncate {
                size: given,
                kept: original_size(prefix.as_deref()),
            })
        }
        "collapse" => {
            let field = config.string("field")?;
            config.opt_string("context_prefix")?;
            Box::new(Collapse(field))
        }
        "sort" => {
            let field = config.string("field")?;
            let descending = list::descending(config)?;
            let target = config.opt_string("target_field")?;
            Box::new(Changed {
                target: target.unwrap_or_else(|| field.clone()),
                field,
                change: Change::Sort { descending },
            })
        }
        "split" => {
            let field = config.string("field")?;
            let separator = regex(config, "separator")?;
            let trailing = config.boolean("preserve_trailing", false)?;
            let target = config.opt_string("target_field")?;
            Box::new(Changed {
                target: target.unwrap_or_else(|| field.clone()),
                field,
                change: Change::Split {
                    separator,
                    trailing,
                },
            })
        }
        EXPLANATION => Box::new(Explained),
        "agentic_context" => agentic::parse(config)?,
        "ml_inference" => ml_inference::parse(config)?,
        rag::NAME => Box::new(rag::parse(config)?),
        "rerank" => Box::new(rerank::parse(config)?),
        kind => return Err(unknown(kind)),
    })
}

/// The hits of `answer`.
fn hits(answer: &mut Value) -> &mut [Value] {
    match &mut answer["hits"]["hits"] {
        Value::Array(hits) => hits,
        _ => &mut [],
    }
}

/// The `_source` and the `fields` of `hit`, those that it shows.
fn parts(hit: &mut Value) -> impl Iterator<Item = (bool, &mut Map<String, Value>)> {
    let shown = hit.as_object_mut().into_iter().flatten();
    shown.filter_map(|(name, value)| match (name.as_str(), value) {
        ("_source", Value::Object(source)) => Some((true, source)),
        ("fields", Value::Object(fields)) => Some((false, fields)),
        _ => None,
    })
}

#[derive(Debug)]
struct Rename {
    field: String,
    target: String,
    ignore_missing: bool,
}

impl Step for Rename {
    fn run(&self, answer: &mut Value, _: &mut Context<'_>) -> Result<(), IndexError> {
        // As in OpenSearch, one hit with the field excuses those after it.
        let mut found = false;
        for hit in hits(answer) {
            for (_, part) in parts(hit) {
                if let Some(value) = part.remove(&self.field) {
                    found = true;
                    part.insert(self.target.clone(), value);
                }
            }
            if !found && !self.ignore_missing {
                return Err(IndexError::illegal_argument(format!(
                    "Document with id {} is missing field {}",
                    hit["_id"].as_str().unwrap_or_default(),
                    self.field
                )));
            }
        }
        Ok(())
    }
}

/// Keeps the first hits: `size` of them, or as many as the [`State`] has under `kept`.
#[derive(Debug)]
struct Truncate {
    size: Option<u64>,
    kept: String,
}

impl Step for Truncate {
    fn run(&self, answer: &mut Value, context: &mut Context<'_>) -> Result<(), IndexError> {
        let kept = context.state.kept.get(&self.kept);
        let kept = kept.filter(|kept| **kept != Carried::Null);
        let size = match (self.size, kept) {
            (None, Some(Carried::Int(size))) => Some(u64::try_from(*size).map_err(|_| {
                let kind = ErrorKind::Thrown(Thrown::of("NegativeArraySizeException"));
                IndexError::of(kind, size.to_string())
            })?),
            (None, Some(other)) => {
                let value = other.clone().into_value();
                return Err(wrong_class(&value, "java.lang.Integer"));
            }
            (size, _) => size,
        };
        let Some(size) = size else {
            return Err(IndexError::of(
                ErrorKind::IllegalStateException,
                format!(
                    "Must specify target_size unless an earlier processor set {}",
                    self.kept
                ),
            ));
        };
        let size = usize::try_from(size).unwrap_or(usize::MAX);
        if hits(answer).len() > size {
            keep(answer, |at, _| at < size);
        }
        Ok(())
    }
}

/// Keeps the hits `wanted` selects by their place.
fn keep(answer: &mut Value, mut wanted: impl FnMut(usize, &mut Value) -> bool) {
    if let Value::Array(hits) = &mut answer["hits"]["hits"] {
        let mut at = 0;
        hits.retain_mut(|hit| {
            at += 1;
            wanted(at - 1, hit)
        });
    }
    remade(answer);
}

/// Notes that OpenSearch made a new `answer`, which has an empty `profile`.
fn remade(answer: &mut Value) {
    if let Value::Object(answer) = answer {
        answer
            .entry("profile")
            .or_insert_with(|| json!({"shards": []}));
    }
}

/// Keeps the first hit of each value of a field, and of those without one.
#[derive(Debug)]
struct Collapse(String);

impl Step for Collapse {
    fn run(&self, answer: &mut Value, _: &mut Context<'_>) -> Result<(), IndexError> {
        let mut seen = HashSet::new();
        keep(answer, |_, hit| {
            let value = match &hit["fields"][&self.0] {
                Value::Array(values) => values.first(),
                _ => hit["_source"].get(&self.0),
            };
            seen.insert(value.filter(|value| !value.is_null()).map(java::to_string))
        });
        Ok(())
    }
}

/// Puts what `change` makes of `field` into `target`.
#[derive(Debug)]
struct Changed {
    field: String,
    target: String,
    change: Change,
}

#[derive(Debug)]
enum Change {
    Sort { descending: bool },
    Split { separator: Regex, trailing: bool },
}

impl Step for Changed {
    fn run(&self, answer: &mut Value, _: &mut Context<'_>) -> Result<(), IndexError> {
        for hit in hits(answer) {
            for (is_source, part) in parts(hit) {
                let changed = match (part.get(&self.field), is_source) {
                    (None, _) => None,
                    (Some(value), true) => self.change(value)?,
                    (Some(values), false) => self.change_shown(values)?,
                };
                if let Some(changed) = changed {
                    part.insert(self.target.clone(), changed);
                }
            }
        }
        Ok(())
    }
}

impl Changed {
    /// What becomes of `value` in the source; `None` when it stays, as a value of another kind does.
    fn change(&self, value: &Value) -> Result<Option<Value>, IndexError> {
        match (&self.change, value) {
            (Change::Sort { descending }, Value::Array(items)) => {
                self.sorted(items, *descending).map(Some)
            }
            (
                Change::Split {
                    separator,
                    trailing,
                },
                Value::String(text),
            ) => {
                let parts = java_split(separator, text, None, *trailing)?;
                Ok(Some(parts.into()))
            }
            _ => Ok(None),
        }
    }

    /// What becomes of the `values` that `fields` shows.
    fn change_shown(&self, values: &Value) -> Result<Option<Value>, IndexError> {
        let value = match &self.change {
            Change::Sort { .. } => Some(values),
            Change::Split { .. } => values.get(0).filter(|value| value.is_string()),
        };
        match value {
            Some(value) => self.change(value),
            None => Err(IndexError::illegal_argument(format!(
                "field [{}] is not a string, cannot split",
                self.field
            ))),
        }
    }

    fn sorted(&self, items: &[Value], descending: bool) -> Result<Value, IndexError> {
        for item in items {
            let mistake = match item {
                Value::Null => "contains a null value.]".to_owned(),
                Value::Array(_) | Value::Object(_) => {
                    format!("of type [{}] is not comparable.]", java::type_name(item))
                }
                _ => continue,
            };
            return Err(IndexError::illegal_argument(format!(
                "field [{}] {mistake}",
                self.field
            )));
        }
        list::sorted(&self.field, items.to_vec(), descending).map(Value::Array)
    }
}

#[cfg(test)]
mod tests;
