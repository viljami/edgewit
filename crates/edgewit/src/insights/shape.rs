//! What a search looks like without its values (ADR 0453): searches of one shape are similar, and count together. OpenSearch
//! writes a shape as a tree of names, and the hash of that text names the group; Edgewit writes the same text.
//! <https://docs.opensearch.org/3.10/observing-your-data/query-insights/grouping-top-n-queries/>

use std::fmt::Write;

use edgewit_core::murmur;
use serde_json::{Map, Value};

mod aggs;
mod query;

/// Finds the type of a field by its name.
type TypeOf<'a> = &'a dyn Fn(&str) -> Option<String>;

/// What a shape says about each field.
#[derive(Clone, Copy)]
pub(super) struct Fields<'a> {
    /// Its name.
    pub has_names: bool,
    /// Its type.
    pub type_of: Option<TypeOf<'a>>,
}

impl Fields<'_> {
    /// Adds what the shape says about the `field` of a part, or that the part has none.
    fn write(self, field: Option<&str>, out: &mut String) {
        if !self.has_names && self.type_of.is_none() {
            return;
        }
        let name = field.filter(|_| self.has_names).map(str::to_owned);
        let kind = field.and_then(|field| self.type_of.and_then(|find| find(field)));
        let said: Vec<String> = name.into_iter().chain(kind).collect();
        let _ = write!(out, " [{}]", said.join(", "));
    }
}

/// The shape of the search `source`.
pub(super) fn of(source: &Value, fields: Fields<'_>) -> String {
    let mut out = String::new();
    if let Some(query) = source.get("query").and_then(query::Part::read) {
        query.write(0, fields, &mut out);
    }
    if let Some(parts) = aggs::within(source) {
        aggs::write(parts, 0, fields, &mut out);
    }
    if let Some(sort) = source.get("sort") {
        write_sort(sort, fields, &mut out);
    }
    out
}

/// The name of the group of the searches with this `shape`.
pub(super) fn group(shape: &str) -> String {
    let (first, second) = murmur::murmur3(shape.as_bytes());
    format!("{first:x}{second:x}")
}

fn write_sort(sort: &Value, fields: Fields<'_>, out: &mut String) {
    let one = std::slice::from_ref(sort);
    let keys = sort.as_array().map_or(one, Vec::as_slice);
    if keys.is_empty() {
        return;
    }
    out.push_str("sort:\n");
    for key in keys {
        match key {
            Value::Object(keys) => {
                for (name, options) in keys {
                    write_key(name, options, fields, out);
                }
            }
            key => write_key(key.as_str().unwrap_or_default(), &Value::Null, fields, out),
        }
    }
}

/// Adds a key of a sort: `name` with its `options`, which are its order or an object with it.
fn write_key(name: &str, options: &Value, fields: Fields<'_>, out: &mut String) {
    let given = options.get("order").unwrap_or(options).as_str();
    let default = if name == "_score" { "desc" } else { "asc" };
    let _ = write!(out, "  {}", given.unwrap_or(default).to_lowercase());
    let is_field = !matches!(name, "_score" | "_geo_distance" | "_script");
    fields.write(is_field.then_some(name), out);
    out.push('\n');
}

/// The only entry of `object`, or the first that is none of `options`.
fn named<'a>(object: &'a Map<String, Value>, options: &[&str]) -> Option<(&'a String, &'a Value)> {
    if object.len() == 1 {
        return object.iter().next();
    }
    object
        .iter()
        .find(|(name, _)| !options.contains(&name.as_str()))
}

#[cfg(test)]
mod tests;
