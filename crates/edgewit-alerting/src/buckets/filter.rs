//! `filter` and `composite_agg_filter`: the buckets that the script of a trigger is asked about, by their keys.

use std::collections::BTreeMap;

use edgewit_core::{
    aggs::{
        include::{self, IncludeExclude},
        values::{Key, Typed},
    },
    error::IndexError,
    painless,
};
use serde_json::{Value, json};

use super::token;
use crate::{Refusal, fields::Fields};

#[derive(Debug, Clone, PartialEq)]
pub enum Filter {
    /// What the key has to be.
    One(IncludeExclude),
    /// What the value of each source of a composite aggregation has to be. A bucket with one that has no filter is left out.
    Sources(BTreeMap<String, IncludeExclude>),
}

/// The refusal of a filter that says nothing.
pub fn empty() -> Refusal {
    Refusal::bad("A filter needs [include] or [exclude]")
}

/// `include` and `exclude` in `fields`, for the trigger `name`.
///
/// # Errors
///
/// There is neither, one cannot be read, or they do not go together.
pub fn read(fields: &Fields, name: &str) -> Result<IncludeExclude, Refusal> {
    let known = |field: &&String| !matches!(field.as_str(), "include" | "exclude");
    if let Some(field) = fields.keys().find(known) {
        return Err(Refusal::parsing(format!(
            "Unknown key for a FIELD_NAME in [{name}]: [{field}]."
        )));
    }
    for (field, value) in fields {
        let is_known = match value {
            Value::String(_) | Value::Array(_) => true,
            Value::Object(_) => field == "include",
            _ => false,
        };
        if !is_known {
            let token = token(value);
            return Err(Refusal::bad(format!(
                "Unrecognized token for an {field} [{token}]"
            )));
        }
    }
    let refused = |why: IndexError| Refusal::bad(why.reason);
    let node = painless::node(&json!(fields).to_string()).map_err(refused)?;
    let mut fields = node.fields().unwrap_or_default().iter();
    let read = fields.try_fold(None, |given, field| {
        include::parse(name, given, field).map_err(|why| {
            let cause = why.detail.as_ref().and_then(|of| of.caused_by.clone());
            cause.unwrap_or(why)
        })
    });
    read.map_err(refused)?.ok_or_else(empty)
}

impl Filter {
    /// Its name in a condition, and what stands there.
    pub fn render(&self) -> (&'static str, Value) {
        match self {
            Self::One(one) => ("filter", render(one)),
            Self::Sources(sources) => {
                let sources = sources.iter();
                let sources = sources.map(|(source, one)| (source.clone(), render(one)));
                ("composite_agg_filter", sources.collect())
            }
        }
    }

    /// Whether the script is asked about `bucket`, which has a `name` or a key.
    ///
    /// # Errors
    ///
    /// The filter is for another kind of key.
    pub fn takes(&self, name: Option<&str>, bucket: &Value) -> Result<bool, String> {
        match self {
            Self::One(one) => match name {
                Some(name) => is_taken(one, &json!(name)),
                None => is_taken(one, &bucket["key"]),
            },
            Self::Sources(sources) => {
                let keys = bucket["key"].as_object();
                let keys = keys.ok_or("[composite_agg_filter] is for a composite aggregation")?;
                for (source, key) in keys {
                    let Some(one) = sources.get(source) else {
                        return Ok(false);
                    };
                    if !is_taken(one, key)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
        }
    }
}

fn is_taken(one: &IncludeExclude, key: &Value) -> Result<bool, String> {
    let (typed, key) = match key {
        Value::String(text) => (Typed::Keyword, Key::Text(text.as_str().into())),
        // OpenSearch does not hold numbers against regular expressions.
        Value::Number(_) if matches!(one, IncludeExclude::Regex { .. }) => return Ok(true),
        Value::Number(number) => match number.as_i64() {
            Some(whole) => (Typed::Integer, Key::Long(whole)),
            None => return Err(not_comparable()),
        },
        _ => return Err(not_comparable()),
    };
    let accept = one.on("filter", &typed).map_err(|why| why.reason)?;
    Ok(accept.takes(&key))
}

fn not_comparable() -> String {
    "Object is not comparable. Please use one of String, Long or Double type.".to_owned()
}

fn render(one: &IncludeExclude) -> Value {
    let (include, exclude) = match one {
        IncludeExclude::Regex { include, exclude } => (json!(include), json!(exclude)),
        IncludeExclude::Set { include, exclude } => (json!(include), json!(exclude)),
        IncludeExclude::Partition { partition, of } => {
            let include = json!({"partition": partition, "num_partitions": of});
            (include, Value::Null)
        }
    };
    let parts = [("include", include), ("exclude", exclude)].into_iter();
    let parts = parts.filter(|(_, part)| !part.is_null());
    parts.map(|(name, part)| (name.to_owned(), part)).collect()
}

#[cfg(test)]
mod tests;
