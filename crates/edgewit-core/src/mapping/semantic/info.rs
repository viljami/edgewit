//! The object that holds what a model makes of a `semantic` field: its mapping.

use serde_json::{Map, Value, json};

use super::{ANALYZER, CHUNKING, DENSE, SPARSE, model::Model};
use crate::error::IndexError;

const CANNOT: &str = "Cannot build the semantic info config because";

/// What `config`, that of the field at `path`, whose model is `model`, needs beside it.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a model that embeds no text, and for a parameter that does not go with it.
pub(super) fn of(
    path: &str,
    config: &Map<String, Value>,
    model: &Model,
) -> Result<Value, IndexError> {
    let wrong = |why: String| Err(IndexError::illegal_argument(why));
    let is_dense = model.is_dense()?;
    let nearest = if is_dense {
        Some(dimension(model)?)
    } else {
        None
    };
    let is_chunked = match config.get(CHUNKING) {
        None => false,
        Some(Value::Bool(is_chunked)) => *is_chunked,
        Some(Value::Array(_)) => true,
        Some(_) => {
            return wrong(format!(
                "{CHUNKING} should either be a boolean or a list of maps for the semantic field at {path}"
            ));
        }
    };
    let analyzer = config.get(ANALYZER);
    if analyzer.is_some_and(|given| !given.is_string()) {
        return wrong(format!(
            "{ANALYZER} should be a String for the semantic field at {path}"
        ));
    }
    let dense = match config.get(DENSE) {
        None | Some(Value::Null) => None,
        Some(Value::Object(dense)) => Some(dense),
        Some(_) => {
            return wrong(format!(
                "{DENSE} should be a Map<String, Object> for the semantic field at {path}"
            ));
        }
    };
    let embedding = if let Some((dimension, space)) = nearest {
        if analyzer.is_some() {
            return wrong(format!(
                "{CANNOT} the dense(text embedding) model cannot support {ANALYZER}"
            ));
        }
        if config.contains_key(SPARSE) {
            return wrong(format!(
                "{CANNOT} the dense(text embedding) model cannot support {SPARSE}."
            ));
        }
        vectors(dense, dimension, &space)?
    } else if dense.is_some() {
        return wrong(format!(
            "{CANNOT} {DENSE} is not supported by the sparse model."
        ));
    } else {
        json!({"type": "rank_features"})
    };
    let shown = json!({"type": "text", "index": false});
    let model = json!({"properties": {"id": shown, "name": shown, "type": shown}});
    Ok(if is_chunked {
        let part = json!({"text": {"type": "text"}, "embedding": embedding});
        json!({"properties": {"chunks": {"type": "nested", "properties": part}, "model": model}})
    } else {
        json!({"properties": {"embedding": embedding, "model": model}})
    })
}

/// How many numbers the vectors of `model` have, and how near they are to each other.
fn dimension(model: &Model) -> Result<(Value, String), IndexError> {
    let id = &model.id;
    let config = model.config.as_ref();
    let dimension = config.and_then(|config| config.get("embedding_dimension"));
    let Some(dimension) = dimension.filter(|dimension| dimension.is_number()) else {
        return Err(IndexError::illegal_argument(format!(
            "Model {id} is a text embedding model, but the embedding dimension is not defined in the model config."
        )));
    };
    let more = config.and_then(|config| config.get("additional_config"));
    let space = more.and_then(|more| more.get("space_type")?.as_str());
    let space = space.ok_or_else(|| {
        IndexError::illegal_argument(format!(
            "space_type is not defined or not a string in the additional_config of the model {id}."
        ))
    })?;
    Ok((dimension.clone(), space.to_owned()))
}

/// The field of vectors with this `dimension` and `space`, and what `given` says besides.
fn vectors(
    given: Option<&Map<String, Value>>,
    dimension: Value,
    space: &str,
) -> Result<Value, IndexError> {
    let none = Map::new();
    let given = given.unwrap_or(&none);
    let is_set = |params: &Map<String, Value>, name: &str| {
        params.get(name).is_some_and(|value| !value.is_null())
    };
    let fixed = ["dimension", "data_type", "space_type"];
    let method = given.get("method");
    let named = method.and_then(Value::as_object);
    let wrong = fixed.into_iter().find(|name| is_set(given, name));
    let wrong = wrong.or_else(|| {
        named
            .filter(|method| is_set(method, "space_type"))
            .map(|_| "space_type")
    });
    if let Some(name) = wrong {
        return Err(IndexError::illegal_argument(format!(
            "Cannot configure {name} in {DENSE} in the semantic field."
        )));
    }
    if named.is_none() && method.is_some_and(|method| !method.is_null()) {
        return Err(IndexError::illegal_argument(format!(
            "{CANNOT} method must be a Map when provided."
        )));
    }
    let mut field = Map::from_iter([
        ("type".to_owned(), "knn_vector".into()),
        ("dimension".to_owned(), dimension),
    ]);
    field.extend(given.clone());
    let mut method = named.cloned().unwrap_or_default();
    method.entry("name").or_insert_with(|| "hnsw".into());
    method.insert("space_type".to_owned(), space.into());
    field.insert("method".to_owned(), method.into());
    Ok(field.into())
}
