//! `sparse_vector` (ADR 0512): a `rank_features` field whose features are the numbers of tokens, and that has a `method`
//! of OpenSearch's for searches that find most of the best documents. Edgewit reads and keeps the method, and finds all
//! of them, as OpenSearch does in segments with fewer documents than `approximate_threshold`.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/sparse-vector/>

use serde_json::{Map, Value, json};

use super::{FieldType, Mappings, Options, derived::not_a, given};
use crate::{
    error::{ErrorKind, IndexError},
    fields,
    ingest::java,
    java_hash, java_number,
};

pub const SPARSE_VECTOR: &str = "sparse_vector";
pub(super) const METHOD: &str = "method";

const NAME: &str = "name";
const ENGINE: &str = "engine";
const PARAMETERS: &str = "parameters";
/// The only method.
const SEISMIC: &str = "seismic";
/// The engine when nothing is said.
const LUCENE: &str = "lucene";

const FORWARD: &str = "forward_index";
const BATCH: &str = "clustering_batch_size";

fn refused(why: impl Into<String>) -> IndexError {
    IndexError::mapper_parsing(why.into())
}

/// Reads the `method` of the field `name` at `path` into `options`.
///
/// # Errors
///
/// OpenSearch's for a value that is no method.
pub(super) fn set(
    options: &mut Options,
    path: &str,
    name: &str,
    value: &Value,
) -> Result<bool, IndexError> {
    if value.is_null() {
        return Err(given::null(METHOD, name, SPARSE_VECTOR));
    }
    let method = method(value)?;
    let options = options.entry(path.to_owned()).or_default();
    options.insert(METHOD.to_owned(), method);
    Ok(true)
}

/// `value` as `GET _mapping` shows it.
fn method(value: &Value) -> Result<Value, IndexError> {
    let Some(given) = value.as_object() else {
        return Err(refused(
            "Unable to parse mapping into SparseMethodContext. Object not of type \"Map\"",
        ));
    };
    let (mut name, mut engine, mut parameters) = (Some(""), Some(LUCENE), json!({}));
    for (key, value) in given {
        match key.as_str() {
            NAME => name = text(value)?,
            ENGINE => engine = text(value)?,
            PARAMETERS => parameters = self::parameters(value)?,
            _ => return Err(refused(format!("Invalid parameter: {key}"))),
        }
    }
    let name = name.ok_or_else(|| {
        let why = "Cannot invoke \"String.isEmpty()\" because \"name\" is null";
        IndexError::of(ErrorKind::NullPointerException, why)
    })?;
    if name.is_empty() {
        return Err(refused("name needs to be set"));
    }
    let mut method = json!({NAME: name, PARAMETERS: parameters});
    match engine.map(str::to_lowercase).as_deref() {
        Some(LUCENE) => {}
        Some("native") => method[ENGINE] = "native".into(),
        _ => return Err(refused("engine needs to be valid engine")),
    }
    Ok(method)
}

fn text(value: &Value) -> Result<Option<&str>, IndexError> {
    match value {
        Value::String(text) => Ok(Some(text)),
        Value::Null => Ok(None),
        _ => Err(not_a(java::type_name(value), "java.lang.String")),
    }
}

fn parameters(value: &Value) -> Result<Value, IndexError> {
    let Value::Object(given) = value else {
        return match value {
            Value::Null => Ok(Value::Null),
            _ => Err(refused(
                "Unable to parse parameters for main method component",
            )),
        };
    };
    if given.values().any(Value::is_null) {
        return Err(IndexError::of_kind(ErrorKind::NullPointerException, ""));
    }
    if given.values().any(Value::is_object) {
        return Err(IndexError::illegal_argument("Value should not be map"));
    }
    Ok(value.clone())
}

/// What a parameter of the method can be.
#[derive(Clone, Copy)]
enum Rule {
    Whole(fn(i32) -> bool),
    Number(fn(f32) -> bool),
}

/// The parameters in the order in which OpenSearch checks them, and what it says of one out of its range.
const RULES: [(&str, Rule, &str); 6] = [
    (
        "summary_prune_ratio",
        Rule::Number(|ratio| ratio > 0.0 && ratio <= 1.0),
        "in (0, 1]",
    ),
    (
        "n_postings",
        Rule::Whole(|number| number > 0),
        "a positive integer",
    ),
    (
        "cluster_ratio",
        Rule::Number(|ratio| ratio > 0.0 && ratio < 1.0),
        "in (0, 1)",
    ),
    (
        "approximate_threshold",
        Rule::Whole(|number| number >= 0),
        "a non-negative integer",
    ),
    (
        "quantization_ceiling_ingest",
        Rule::Number(|number| number > 0.0),
        "a positive float number",
    ),
    (
        "quantization_ceiling_search",
        Rule::Number(|number| number > 0.0),
        "a positive float number",
    ),
];

impl Rule {
    /// Why `value` cannot be that of the parameter `name`, which must be as `range` says.
    fn refuses(self, name: &str, value: &Value, range: &str) -> Option<String> {
        let text = java::to_string(value);
        let (fits, class) = match self {
            Self::Whole(fits) => (java_number::decode(&text).map(fits), "Integer"),
            Self::Number(fits) => (java_number::parse_float(&text).map(fits), "Float"),
        };
        match fits {
            Some(true) => None,
            Some(false) => Some(format!("Parameter [{name}] must be {range}")),
            None => Some(format!(
                "Parameter [{name}] must be of java.lang.{class} type"
            )),
        }
    }
}

/// Checks the method of the field at `path`, which was read into `options`.
///
/// # Errors
///
/// OpenSearch's for a field without a method, and for one that it does not have.
pub(super) fn check(options: &Options, path: &str) -> Result<(), IndexError> {
    let Some(method) = method_of(options, path) else {
        return Err(refused("[sparse_vector] requires [method] parameter"));
    };
    let name = method[NAME].as_str().unwrap_or_default();
    if name != SEISMIC {
        return Err(refused(format!("[method.name]: {name} is not supported")));
    }
    let none = Map::new();
    let given = method[PARAMETERS].as_object().unwrap_or(&none);
    let wrong: Vec<String> = wrong(given)
        .into_iter()
        .zip(1..)
        .map(|(why, number)| format!("{number}: {why};"))
        .collect();
    if !wrong.is_empty() {
        return Err(refused(format!("Validation Failed: {}", wrong.concat())));
    }
    if method.get(ENGINE).is_some() {
        return Err(refused(
            "[engine]: the native sparse engine is disabled: both \
             [plugins.neural_search.sparse.native_engine_feature_enabled] and \
             [plugins.neural_search.sparse.native_engine_enabled] must be enabled",
        ));
    }
    let whole = RULES
        .iter()
        .filter(|(_, rule, _)| matches!(rule, Rule::Whole(_)));
    if whole
        .filter_map(|(name, ..)| given.get(*name))
        .any(Value::is_string)
    {
        return Err(not_a("java.lang.String", "java.lang.Integer"));
    }
    for (name, usual) in [(FORWARD, "shared"), (BATCH, "1")] {
        let value = given.get(name).map(java::to_string);
        if let Some(value) = value.filter(|value| value != usual) {
            return Err(refused(format!(
                "[{name}]: {value} is only supported with the native engine"
            )));
        }
    }
    Ok(())
}

/// What is wrong with the parameters `given`.
fn wrong(given: &Map<String, Value>) -> Vec<String> {
    let found = RULES.iter().filter_map(|(name, rule, range)| {
        let value = given.get(*name)?;
        rule.refuses(name, value, range)
    });
    let mut wrong: Vec<String> = found.collect();
    if let Some(index) = given.get(FORWARD)
        && !["shared", "per_block"].contains(&java::to_string(index).as_str())
    {
        wrong.push(format!(
            "Parameter [{FORWARD}] must be one of [shared, per_block]"
        ));
    }
    let batch = Rule::Whole(|size| (1..=10_000).contains(&size));
    let size = given.get(BATCH);
    wrong.extend(size.and_then(|size| batch.refuses(BATCH, size, "in [1, 10000]")));
    let is_known = |name: &str| {
        name == FORWARD || name == BATCH || RULES.iter().any(|(known, ..)| *known == name)
    };
    let mut unknown: Vec<&String> = given.keys().filter(|name| !is_known(name)).collect();
    java_hash::in_map_order(&mut unknown, |name| name);
    wrong.extend(
        unknown
            .iter()
            .map(|name| format!("Unknown parameter '{name}' found")),
    );
    wrong
}

fn method_of<'a>(options: &'a Options, path: &str) -> Option<&'a Value> {
    options.get(path)?.get(METHOD)
}

/// OpenSearch's line for an update that gives the field at `path` another method, which it calls by its name.
pub(super) fn changed(from: &Options, to: &Options, path: &str) -> Option<String> {
    let [from, to] = [from, to].map(|options| method_of(options, path));
    let (from, to) = (from?, to?);
    let name = |method: &Value| java::to_string(&method[NAME]);
    (from != to).then(|| {
        format!(
            "\n\tCannot update parameter [{METHOD}] from [{}] to [{}]",
            name(from),
            name(to)
        )
    })
}

impl Mappings {
    /// The `sparse_vector` fields, whose features are the numbers of tokens.
    #[must_use]
    pub fn by_number(&self) -> Vec<String> {
        let mut paths = fields::leaves(self);
        paths.retain(|path| fields::mapped(self, path) == Some(&FieldType::SparseVector));
        paths
    }
}

#[cfg(test)]
mod tests;
