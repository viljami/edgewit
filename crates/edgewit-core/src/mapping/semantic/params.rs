//! The parameters of a `semantic` field.

use serde_json::{Map, Value, json};

use super::{
    ANALYZER, CHUNKING, DENSE, INFO_NAME, MODEL, RAW, SEARCH_MODEL, SELECTION, SKIP, SPARSE,
    changed,
};
use crate::{
    analysis::params,
    error::{ErrorKind, IndexError},
    ingest::{java, processor::chunker::Chunker},
    java_hash, java_number,
    mapping::given::flag,
    prune::{Kind, Prune},
    search::sort::score_value,
};

/// What the text itself may be.
const RAW_TYPES: [&str; 6] = [
    "wildcard",
    "text",
    "keyword",
    "token_count",
    "match_only_text",
    "binary",
];

/// The parameters that stay as they are, in the order in which OpenSearch names those that changed.
const FIXED: [&str; 4] = [INFO_NAME, CHUNKING, DENSE, SPARSE];

const ALGORITHMS: [&str; 3] = ["fixed_token_length", "delimiter", "fixed_char_length"];

/// What is kept when nothing is said of a sparse embedding: words with a tenth of what the strongest says.
const RATIO: f32 = 0.1;

type Params = Map<String, Value>;

/// What `params` say of the `semantic` field `name`, and what they say of the field of its text.
pub(super) fn split(
    name: &str,
    params: &Map<String, Value>,
) -> Result<(Params, Params), IndexError> {
    let raw_type = raw_type(params.get(RAW))?;
    let text = |param: &str| params.get(param).and_then(Value::as_str);
    if text(SEARCH_MODEL).is_some() && text(ANALYZER).is_some() {
        return Err(IndexError::illegal_argument(format!(
            "{SEARCH_MODEL} can not coexist with {ANALYZER} in semantic field {name}"
        )));
    }
    for param in [SEARCH_MODEL, ANALYZER] {
        if text(param) == Some("") {
            return Err(IndexError::illegal_argument(format!(
                "{param} can not be empty string in semantic field {name}"
            )));
        }
    }
    let mut kept = Map::new();
    let mut raw = Map::new();
    for (param, value) in params {
        let read = match param.as_str() {
            "type" | RAW => continue,
            // The type of the text does not know them, and says so.
            _ if value.is_null() => None,
            // OpenSearch reads it for a text and does not keep it.
            "doc_values" if raw_type == "text" => {
                flag(value)?;
                continue;
            }
            MODEL | SEARCH_MODEL | INFO_NAME | ANALYZER => Some(params::text(value).into()),
            CHUNKING => Some(chunking(name, value)?),
            DENSE if value.is_object() => Some(value.clone()),
            DENSE => {
                let why = format!("[{DENSE}] must be an object");
                return Err(IndexError::mapper_parsing(why));
            }
            SPARSE => Some(sparse(name, value)?),
            SKIP => Some(flag(value)?.into()),
            SELECTION => Some(selection(value)?),
            _ => None,
        };
        match read {
            Some(read) => kept.insert(param.clone(), read),
            None => raw.insert(param.clone(), value.clone()),
        };
    }
    kept.insert(RAW.to_owned(), raw_type.into());
    raw.insert("type".to_owned(), raw_type.into());
    Ok((kept, raw))
}

fn raw_type(given: Option<&Value>) -> Result<&'static str, IndexError> {
    let name = match given {
        None => return Ok("text"),
        Some(Value::String(name)) => name,
        Some(Value::Null) => "null",
        Some(value) => {
            let from = java::type_name(value);
            let why = format!(
                "class {from} cannot be cast to class java.lang.String ({from} and java.lang.String are in module java.base of \
                 loader 'bootstrap')"
            );
            return Err(IndexError::of(ErrorKind::ClassCastException, why));
        }
    };
    let known = RAW_TYPES.into_iter().find(|known| *known == name);
    known.ok_or_else(|| {
        IndexError::illegal_argument(format!(
            "raw_field_type {name} is not supported. It should be one of [{}]",
            RAW_TYPES.join(", ")
        ))
    })
}

fn chunking(name: &str, value: &Value) -> Result<Value, IndexError> {
    let items = match value {
        Value::Bool(_) => return Ok(value.clone()),
        Value::Array(items) if items.iter().all(Value::is_object) => items,
        _ => {
            return Err(IndexError::mapper_parsing(format!(
                "[{name}] must be either a List of Maps or a Boolean"
            )));
        }
    };
    for item in items {
        chunker(item)?;
    }
    Ok(value.clone())
}

/// What `item`, an algorithm with its parameters, makes of a text.
pub(super) fn chunker(item: &Value) -> Result<Chunker, IndexError> {
    const ALGORITHM: &str = "algorithm";
    const PARAMETERS: &str = "parameters";
    let none = Map::new();
    let item = item.as_object().unwrap_or(&none);
    let unknown: Vec<&str> = item
        .keys()
        .map(String::as_str)
        .filter(|key| ![ALGORITHM, PARAMETERS].contains(key))
        .collect();
    if !unknown.is_empty() {
        return Err(IndexError::mapper_parsing(format!(
            "[{CHUNKING}] does not support parameters [[{}]]",
            unknown.join(", ")
        )));
    }
    let algorithm = item.get(ALGORITHM).ok_or_else(|| {
        IndexError::mapper_parsing(format!(
            "[{ALGORITHM}] is required to configure the chunking strategy."
        ))
    })?;
    let algorithm = algorithm.as_str().filter(|name| ALGORITHMS.contains(name));
    let algorithm = algorithm.ok_or_else(|| {
        let known = ALGORITHMS.join(", ");
        IndexError::mapper_parsing(format!("[{ALGORITHM}] must be [{known}]"))
    })?;
    let parameters = match item.get(PARAMETERS) {
        None | Some(Value::Null) => json!({}),
        Some(given @ Value::Object(_)) => given.clone(),
        Some(_) => {
            let why = format!("{PARAMETERS} in {CHUNKING} should be a Map.");
            return Err(IndexError::mapper_parsing(why));
        }
    };
    let named = Map::from_iter([(algorithm.to_owned(), parameters)]);
    Chunker::parse(&named).map_err(IndexError::illegal_argument)
}

/// `prune_type` and `prune_ratio` of `given`, as they are shown.
fn sparse(name: &str, given: &Value) -> Result<Value, IndexError> {
    let Value::Object(params) = given else {
        let why = format!("[{name}] must be a Map");
        return Err(IndexError::mapper_parsing(why));
    };
    let (kind, ratio) = pruned(params)?;
    let unknown = params.keys().map(String::as_str);
    let mut unknown: Vec<&str> = unknown.filter(|key| ![TYPE, SHARE].contains(key)).collect();
    java_hash::in_map_order(&mut unknown, |key| key);
    let wrong = |why: String| Err(IndexError::mapper_parsing(why));
    if !unknown.is_empty() {
        let unknown = unknown.join(",");
        return wrong(format!("Unsupported parameters {unknown} in {name}"));
    }
    let mut shown = Map::new();
    match (kind, ratio) {
        (None | Some(Kind::None), Some(_)) => {
            return wrong(format!(
                "{SHARE} should not be defined when {TYPE} is none or null"
            ));
        }
        (Some(kind), None) if kind != Kind::None => {
            return wrong(format!(
                "{SHARE} is required when {TYPE} is defined and not none"
            ));
        }
        (Some(kind), Some(ratio)) => {
            Prune::new(kind, ratio)
                .map_err(|refused| IndexError::mapper_parsing(refused.reason))?;
        }
        _ => {}
    }
    if let Some(kind) = kind {
        shown.insert(TYPE.to_owned(), kind.name().into());
    }
    if let Some(ratio) = ratio {
        shown.insert(SHARE.to_owned(), score_value(ratio));
    }
    Ok(shown.into())
}

const TYPE: &str = "prune_type";
const SHARE: &str = "prune_ratio";

fn pruned(params: &Map<String, Value>) -> Result<(Option<Kind>, Option<f32>), IndexError> {
    let kind = params.get(TYPE).map(|name| {
        let name = name.as_str().filter(|name| !name.is_empty());
        let kind = name.and_then(|name| Kind::named(name).ok());
        kind.ok_or_else(|| {
            IndexError::mapper_parsing(format!(
                "Invalid [{TYPE}]. Valid values are [none,top_k,alpha_mass,max_ratio,abs_value]."
            ))
        })
    });
    let ratio = params.get(SHARE).map(|ratio| {
        java_number::parse_float(&java::to_string(ratio))
            .ok_or_else(|| IndexError::mapper_parsing(format!("[{SHARE}] must be a Float")))
    });
    Ok((kind.transpose()?, ratio.transpose()?))
}

/// What `given`, a `sparse_encoding_config`, keeps.
pub(super) fn prune(given: Option<&Value>) -> Result<Prune, IndexError> {
    let (kind, ratio) = match given {
        Some(Value::Object(params)) => pruned(params)?,
        _ => (None, None),
    };
    match kind.unwrap_or(Kind::MaxRatio) {
        Kind::None => Ok(Prune::NONE),
        kind => Prune::new(kind, ratio.unwrap_or(RATIO)),
    }
}

/// `model_selection`, with what it means where it says nothing.
///
/// # Errors
///
/// OpenSearch's `mapper_parsing_exception` for what it does not know.
pub(in crate::mapping) fn selection(value: &Value) -> Result<Value, IndexError> {
    const LANGUAGE: &str = "language_option";
    const KIND: &str = "model_type";
    let wrong = |why: String| IndexError::mapper_parsing(why);
    let Value::Object(given) = value else {
        return Err(wrong(format!("[{SELECTION}] must be a Map")));
    };
    let unknown = given
        .keys()
        .find(|key| ![LANGUAGE, KIND].contains(&key.as_str()));
    if let Some(key) = unknown {
        return Err(wrong(format!(
            "Unsupported parameter [{key}] in [{SELECTION}]"
        )));
    }
    let one_of = |name: &str, known: [&'static str; 2], usual| match given.get(name) {
        None | Some(Value::Null) => Ok(usual),
        Some(value) => {
            let value = java::to_string(value);
            let found = known
                .into_iter()
                .find(|known| *known == value.to_uppercase());
            found.ok_or_else(|| {
                let known = known.join(", ");
                wrong(format!(
                    "Unsupported [{name}] value [{value}]. It should be one of [{known}]."
                ))
            })
        }
    };
    Ok(json!({
        LANGUAGE: one_of(LANGUAGE, ["MULTILINGUAL", "ENGLISH"], "ENGLISH")?,
        KIND: one_of(KIND, ["DENSE", "SPARSE"], "SPARSE")?,
    }))
}

/// OpenSearch's error for `why`, which the text of the field at `path` is refused for; it is of the type `raw`.
pub(super) fn refused(path: &str, raw: &str, why: IndexError) -> IndexError {
    let refused = IndexError::illegal_argument(format!(
        "Failed to update the mapper {path} because failed to update the delegate mapper for the raw_field_type {raw} due to {}",
        why.reason
    ));
    refused.with_caused_by(why)
}

/// Refuses `to` for the field at `path` that is `from`.
pub(super) fn unchanged(
    path: &str,
    from: &Map<String, Value>,
    to: &Map<String, Value>,
) -> Result<(), IndexError> {
    let raw = |params: &Map<String, Value>| params.get(RAW).map(params::text).unwrap_or_default();
    let (one, other) = (raw(from), raw(to));
    if one != other {
        return Err(refused(path, &one, changed(path, &one, &other)));
    }
    let shown = |params: &Map<String, Value>, name: &str| {
        params
            .get(name)
            .map_or_else(|| "null".to_owned(), java_hash::shown)
    };
    let fixed = FIXED
        .into_iter()
        .filter(|name| from.get(*name) != to.get(*name));
    let fixed: Vec<String> = fixed
        .map(|name| {
            let (from, to) = (shown(from, name), shown(to, name));
            format!("\n\tCannot update parameter [{name}] from [{from}] to [{to}]")
        })
        .collect();
    if fixed.is_empty() {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "Mapper for [{path}] conflicts with existing mapper:{}",
        fixed.concat()
    )))
}
