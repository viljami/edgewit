//! `_source` filtering of hits: `false`, a pattern or a list of them, or `includes` and `excludes`. Patterns are
//! dotted paths with `*` wildcards; a pattern that names an object keeps all of it.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/#the-_source-parameter>

use serde_json::{Map, Value, json};

use crate::error::IndexError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFilter {
    /// `_source: false` leaves `_source` out of hits.
    pub enabled: bool,
    pub includes: Vec<String>,
    pub excludes: Vec<String>,
}

impl Default for SourceFilter {
    fn default() -> Self {
        Self {
            enabled: true,
            includes: Vec::new(),
            excludes: Vec::new(),
        }
    }
}

impl SourceFilter {
    /// The `_source` of a search body that asks for this filter.
    #[must_use]
    pub fn as_value(&self) -> Value {
        if self.enabled {
            json!({"includes": self.includes, "excludes": self.excludes})
        } else {
            Value::Bool(false)
        }
    }

    /// Parses the `_source` value of a search body.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for a value of another shape, or a pattern both included and excluded.
    pub fn parse(value: &Value) -> Result<Self, IndexError> {
        let patterns = |value: Option<&Value>| -> Result<Vec<String>, IndexError> {
            match value {
                None | Some(Value::Null) => Ok(Vec::new()),
                Some(Value::String(pattern)) => Ok(vec![pattern.clone()]),
                Some(Value::Array(items)) => items
                    .iter()
                    .map(|item| {
                        item.as_str().map(str::to_owned).ok_or_else(|| {
                            IndexError::illegal_argument("Unknown key for a VALUE in [_source].")
                        })
                    })
                    .collect(),
                Some(_) => Err(IndexError::illegal_argument(
                    "Unknown key for a START_OBJECT in [_source].",
                )),
            }
        };
        let filter = match value {
            Value::Bool(enabled) => Self {
                enabled: *enabled,
                ..Self::default()
            },
            Value::String(_) | Value::Array(_) => Self {
                includes: patterns(Some(value))?,
                ..Self::default()
            },
            Value::Object(object) => Self {
                includes: patterns(object.get("includes").or_else(|| object.get("include")))?,
                excludes: patterns(object.get("excludes").or_else(|| object.get("exclude")))?,
                ..Self::default()
            },
            _ => {
                return Err(IndexError::illegal_argument(
                    "Unknown key for a VALUE in [_source].",
                ));
            }
        };
        filter.checked()
    }

    /// This filter, unless it contradicts itself.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for a pattern both included and excluded.
    pub fn checked(self) -> Result<Self, IndexError> {
        let both = |pattern: &&String| self.excludes.contains(pattern);
        match self.includes.iter().find(both) {
            Some(both) => Err(IndexError::illegal_argument(format!(
                "The same entry [{both}] cannot be both included and excluded in _source."
            ))),
            None => Ok(self),
        }
    }

    /// Whether hits carry `_source` filtered at all.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.includes.is_empty() && self.excludes.is_empty()
    }

    /// `source` with only what the patterns keep.
    #[must_use]
    pub fn apply(&self, source: Map<String, Value>) -> Map<String, Value> {
        self.object(source, "", false)
    }

    /// The fields of an object at `path`; `included` when an ancestor matched an include pattern.
    fn object(&self, object: Map<String, Value>, path: &str, included: bool) -> Map<String, Value> {
        let mut out = Map::new();
        for (key, value) in object {
            let full = if path.is_empty() {
                key.clone()
            } else {
                format!("{path}.{key}")
            };
            if self.excludes.iter().any(|pattern| glob(pattern, &full)) {
                continue;
            }
            let here = included
                || self.includes.is_empty()
                || self.includes.iter().any(|pattern| glob(pattern, &full));
            let kept = match value {
                Value::Object(inner) => {
                    let inner = self.object(inner, &full, here);
                    (here || !inner.is_empty()).then_some(Value::Object(inner))
                }
                Value::Array(items) if items.iter().any(Value::is_object) => {
                    let items: Vec<Value> = items
                        .into_iter()
                        .filter_map(|item| match item {
                            Value::Object(inner) => {
                                let inner = self.object(inner, &full, here);
                                (here || !inner.is_empty()).then_some(Value::Object(inner))
                            }
                            other => here.then_some(other),
                        })
                        .collect();
                    (here || !items.is_empty()).then_some(Value::Array(items))
                }
                other => here.then_some(other),
            };
            if let Some(kept) = kept {
                out.insert(key, kept);
            }
        }
        out
    }
}

/// Whether `text` matches `pattern`, where `*` matches any run of characters.
pub(super) fn glob(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((head, rest)) => {
            let Some(after) = text.strip_prefix(head) else {
                return false;
            };
            (0..=after.len())
                .filter(|&at| after.is_char_boundary(at))
                .any(|at| glob(rest, &after[at..]))
        }
    }
}

#[cfg(test)]
mod tests;
