//! `_source` filtering of hits: `false`, a pattern or a list of them, or `includes` and `excludes`. Patterns are
//! dotted paths with `*` wildcards; a pattern that names an object keeps all of it.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/#the-_source-parameter>

use serde_json::{Map, Value, json};

use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFilter {
    /// `_source: false` leaves `_source` out of hits.
    pub enabled: bool,
    pub includes: Vec<String>,
    pub excludes: Vec<String>,
}

/// The patterns of `field`, a text or a list of them.
fn patterns(field: &Field) -> Result<Vec<String>, IndexError> {
    let text = |value: &Node, name: &str| {
        let text = value.as_str().map(str::to_owned);
        text.ok_or_else(|| unknown(value, name))
    };
    match &field.value.kind {
        // OpenSearch knows no name inside a list.
        Kind::Array(items) => items.iter().map(|item| text(item, "null")).collect(),
        _ => text(&field.value, &field.name).map(|one| vec![one]),
    }
}

fn unknown(value: &Node, name: &str) -> IndexError {
    let why = format!("Unknown key for a {} in [{name}].", value.token());
    IndexError::parsing(why, value.pos)
}

/// The patterns of `value` in the body of `_mget`.
fn texts(value: &Value) -> Result<Vec<String>, IndexError> {
    let items = value
        .as_array()
        .map_or(std::slice::from_ref(value), Vec::as_slice);
    items
        .iter()
        .map(|item| match item {
            Value::String(text) => Ok(text.clone()),
            Value::Number(_) | Value::Bool(_) => Ok(item.to_string()),
            _ => Err(unexpected()),
        })
        .collect()
}

fn unexpected() -> IndexError {
    IndexError::parse("unexpected token while parsing source settings")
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

    /// Parses the `_source` of a search body.
    ///
    /// # Errors
    ///
    /// OpenSearch's `parsing_exception` for a value of another shape, and `illegal_argument_exception` for a pattern both
    /// included and excluded.
    pub fn parse(field: &Field) -> Result<Self, IndexError> {
        let value = &field.value;
        let filter = match &value.kind {
            Kind::Bool(enabled) => Self {
                enabled: *enabled,
                ..Self::default()
            },
            Kind::String(_) | Kind::Array(_) => Self {
                includes: patterns(field)?,
                ..Self::default()
            },
            Kind::Object(parts) => {
                let mut filter = Self::default();
                for part in parts {
                    match part.name.as_str() {
                        "includes" | "include" => filter.includes = patterns(part)?,
                        "excludes" | "exclude" => filter.excludes = patterns(part)?,
                        name => return Err(unknown(&part.value, name)),
                    }
                }
                filter
            }
            Kind::Null => return Err(unknown(value, &field.name)),
            Kind::Number(_) => {
                let why = "Expected one of [VALUE_BOOLEAN, VALUE_STRING, START_ARRAY, START_OBJECT] but found \
                           [VALUE_NUMBER]";
                return Err(IndexError::parsing(why, value.pos));
            }
        };
        filter.checked()
    }

    /// Parses the `_source` of a document in the body of `_mget`, which takes any text, number or boolean as a pattern,
    /// and `"true"` and `"false"` as booleans.
    ///
    /// # Errors
    ///
    /// `parse_exception` for anything else, and `illegal_argument_exception` for a pattern both included and excluded.
    pub fn of_document(value: &Value) -> Result<Self, IndexError> {
        let filter = match value {
            Value::Null => Self::default(),
            Value::Bool(enabled) => Self {
                enabled: *enabled,
                ..Self::default()
            },
            Value::String(text) if text == "true" || text == "false" => Self {
                enabled: text == "true",
                ..Self::default()
            },
            Value::String(_) | Value::Array(_) => Self {
                includes: texts(value)?,
                ..Self::default()
            },
            Value::Object(parts) => {
                let mut filter = Self::default();
                for (name, value) in parts {
                    match name.as_str() {
                        "includes" | "include" => filter.includes.extend(texts(value)?),
                        "excludes" | "exclude" => filter.excludes.extend(texts(value)?),
                        _ => return Err(unexpected()),
                    }
                }
                filter
            }
            Value::Number(_) => {
                let why = "illegal type for _source: [VALUE_NUMBER]";
                return Err(IndexError::parse(why));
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
                    // An object of a list goes when an exclude may leave nothing of it.
                    let stays = here && !self.excludes.iter().any(|one| goes_below(one, &full));
                    let items: Vec<Value> = items
                        .into_iter()
                        .filter_map(|item| match item {
                            Value::Object(inner) => {
                                let inner = self.object(inner, &full, here);
                                (stays || !inner.is_empty()).then_some(Value::Object(inner))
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

/// Whether `pattern` can match a field inside the one at `path`.
fn goes_below(pattern: &str, path: &str) -> bool {
    let inside = format!("{path}.");
    match pattern.split_once('*') {
        Some((head, _)) if head.len() < inside.len() => inside.starts_with(head),
        _ => pattern.starts_with(&inside),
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
