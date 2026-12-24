//! What a document has in a `join` field.

use serde_json::Value;

use super::Join;
use crate::aggs::render::java_double;

/// The relation of a document, and the id of its parent when it is given one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relation {
    pub name: String,
    pub parent: Option<String>,
}

impl Relation {
    /// The relation that `value` is, a name or an object with one; `None` for a value without a name.
    #[must_use]
    pub fn of(value: &Value) -> Option<Self> {
        let Value::Object(given) = value else {
            let name = value.as_str()?.to_owned();
            return Some(Self { name, parent: None });
        };
        Some(Self {
            name: last(given.get("name")?)?,
            parent: given.get("parent").and_then(last),
        })
    }

    /// The values of the document `id` in the hidden fields of `join`, each with its field.
    #[must_use]
    pub fn ids(&self, join: &Join<'_>, id: &str) -> Vec<(String, String)> {
        let of = join.parent_of(&self.name);
        let up = of.zip(self.parent.as_ref());
        let up = up.map(|(of, parent)| (join.ids(of), parent.clone()));
        let own = join
            .is_parent(&self.name)
            .then(|| (join.ids(&self.name), id.to_owned()));
        up.into_iter().chain(own).collect()
    }
}

/// The last text or number in `value`, as Java writes it.
fn last(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(match number.as_f64() {
            Some(float) if number.is_f64() => java_double(float),
            _ => number.to_string(),
        }),
        Value::Array(items) => items.iter().rev().find_map(last),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
