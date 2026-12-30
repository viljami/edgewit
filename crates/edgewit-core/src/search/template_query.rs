//! `template`: a query with places for what the processors of a search pipeline found out (ADR 0502). When these are through, the
//! texts `"${name}"` in it are what they kept under that name, and what is there then is the query.
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/template/>

use std::{cell::Cell, collections::BTreeMap};

use serde_json::{Map, Value};

use super::query::{self, Query};
use crate::{
    error::{ErrorKind, IndexError},
    java_hash,
    json_tree::{self, Node},
};

/// The name of the query.
pub const NAME: &str = "template";

/// How many `template`s may be inside each other. Each is read on its own, as errors say where in it they are.
const MAX_DEPTH: usize = 10;

/// What a query may be under. A `template` elsewhere is a name, such as that of a field or an aggregation.
const AROUND: [&str; 18] = [
    "query",
    "filter",
    "filters",
    "must",
    "must_not",
    "should",
    "positive",
    "negative",
    "queries",
    "no_match_query",
    "organic",
    "post_filter",
    "rescore_query",
    "highlight_query",
    "nested_filter",
    "background_filter",
    "background_query",
    NAME,
];

thread_local! {
    /// How many `template`s are around the query that is parsed.
    static DEPTH: Cell<usize> = const { Cell::new(0) };
    /// Whether what is in a `template` is left unread.
    static IS_UNREAD: Cell<bool> = const { Cell::new(false) };
}

/// What `parse` gives when it leaves unread what is in a `template`, because a pipeline may still fill it.
pub fn unread<T>(parse: impl FnOnce() -> T) -> T {
    IS_UNREAD.set(true);
    let parsed = parse();
    IS_UNREAD.set(false);
    parsed
}

/// Parses `{"template": {"term": {"color": "red"}}}`, whose places are filled.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for an empty template and for what is no query.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let Value::Object(content) = body.to_value() else {
        return query::object(NAME, body).map(|_| Query::MatchNone);
    };
    if content.is_empty() {
        let why = "Template string cannot be empty. A valid template must be provided.";
        return Err(IndexError::illegal_argument(why));
    }
    if IS_UNREAD.get() {
        return Ok(Query::MatchNone);
    }
    let depth = DEPTH.get();
    if depth == MAX_DEPTH {
        let why = format!("Edgewit reads at most {MAX_DEPTH} [{NAME}] queries inside each other");
        return Err(IndexError::illegal_argument(why));
    }
    let text = written(&Value::Object(content));
    let node = json_tree::parse(&text).map_err(IndexError::parse)?;
    DEPTH.set(depth + 1);
    let query = query::parse(&node);
    DEPTH.set(depth);
    query.map_err(|why| {
        // What a model or a lookup says is no fault of the template.
        if why.is_of_read() {
            return why;
        }
        IndexError::illegal_argument(format!("Failed to rewrite template query: {text}"))
            .with_caused_by(why)
    })
}

/// `value` as JSON, its objects in the order of the `HashMap` that OpenSearch reads them into.
fn written(value: &Value) -> String {
    match value {
        Value::Object(fields) => {
            let fields = java_hash::entries(fields).into_iter();
            let fields =
                fields.map(|(name, value)| format!("{}:{}", Value::from(name), written(value)));
            format!("{{{}}}", fields.collect::<Vec<_>>().join(","))
        }
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(written).collect();
            format!("[{}]", items.join(","))
        }
        value => value.to_string(),
    }
}

/// Whether there is a `template` in `search`, the body of a search.
#[must_use]
pub fn is_in(search: &Map<String, Value>) -> bool {
    search.iter().any(|(name, value)| has(name, value))
}

/// Whether `query` is a `template` or has one.
#[must_use]
pub fn is_part_of(query: &Value) -> bool {
    has("query", query)
}

fn has(under: &str, value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().any(|item| has(under, item)),
        Value::Object(fields) => {
            let is_template = AROUND.contains(&under) && fields.contains_key(NAME);
            let mut fields = fields.iter();
            is_template || fields.any(|(name, value)| has(among(under, name), value))
        }
        _ => false,
    }
}

/// What a value is under that has the name `name` below `under`: the filters of `filters` have names of their own.
fn among<'a>(under: &'a str, name: &'a str) -> &'a str {
    if under == "filters" { under } else { name }
}

/// Fills the places of each `template` in `search`, the body of a search, with `kept`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a name that nothing is kept under, and for a place without an end.
pub fn fill(
    search: &mut Map<String, Value>,
    kept: &BTreeMap<String, Value>,
) -> Result<(), IndexError> {
    if kept.is_empty() {
        return Ok(());
    }
    search
        .iter_mut()
        .try_for_each(|(name, value)| fill_below(name, value, kept))
}

fn fill_below(
    under: &str,
    value: &mut Value,
    kept: &BTreeMap<String, Value>,
) -> Result<(), IndexError> {
    match value {
        Value::Array(items) => items
            .iter_mut()
            .try_for_each(|item| fill_below(under, item, kept)),
        Value::Object(fields) => fields.iter_mut().try_for_each(|(name, value)| {
            if name == NAME && AROUND.contains(&under) && value.is_object() {
                *value = filled(value, value, kept)?;
                return Ok(());
            }
            fill_below(among(under, name), value, kept)
        }),
        _ => Ok(()),
    }
}

/// `value`, which is in `template`, with its places filled.
fn filled(
    value: &Value,
    template: &Value,
    kept: &BTreeMap<String, Value>,
) -> Result<Value, IndexError> {
    Ok(match value {
        Value::String(text) => place(text, template, kept)?.unwrap_or(value).clone(),
        Value::Array(items) => {
            let items = items.iter().map(|item| filled(item, template, kept));
            items.collect::<Result<_, _>>()?
        }
        Value::Object(fields) => {
            let mut out = Map::new();
            for (name, value) in fields {
                let name = match place(name, template, kept)? {
                    None => name.clone(),
                    Some(Value::String(name)) => name.clone(),
                    Some(other) => {
                        let text = written(template);
                        let why = format!("Failed to rewrite template query: {text}");
                        let cause = IndexError::of(
                            ErrorKind::JsonParseException,
                            format!("[{other}] is no name of a field"),
                        );
                        return Err(IndexError::illegal_argument(why).with_caused_by(cause));
                    }
                };
                out.insert(name, filled(value, template, kept)?);
            }
            Value::Object(out)
        }
        value => value.clone(),
    })
}

/// What belongs in the place that `text` is; `None` for another text.
fn place<'a>(
    text: &str,
    template: &Value,
    kept: &'a BTreeMap<String, Value>,
) -> Result<Option<&'a Value>, IndexError> {
    let Some(name) = text.strip_prefix("${") else {
        return Ok(None);
    };
    let Some(name) = name.strip_suffix('}') else {
        let template = written(template);
        let from = template.find(&format!("\"${{{name}")).unwrap_or(0);
        let why = format!("Unclosed variable in template: {}", &template[from..]);
        return Err(IndexError::illegal_argument(why));
    };
    let found = kept.get(name);
    let missing = || IndexError::illegal_argument(format!("Variable not found: {name}"));
    found.map(Some).ok_or_else(missing)
}

/// OpenSearch's error for a `template` in a query that is kept, such as the filter of an alias.
#[must_use]
pub fn too_late() -> IndexError {
    let why = "Template Query must be rewritten at the coordinator node. Rewriting at shard level is not supported.";
    IndexError::of(ErrorKind::IllegalStateException, why)
}

#[cfg(test)]
mod tests;
