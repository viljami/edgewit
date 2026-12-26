//! `geojson-feature`: a `GeoJSON` feature becomes a document, with its properties as fields and its geometry in one of them.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/geojson-feature/>

use serde_json::{Map, Value};

use super::{Env, Flow, Step};
use crate::{
    error::IndexError,
    ingest::{config::Config, document::Document, java},
    java_hash,
};

const TYPE: &str = "type";
const GEOMETRY: &str = "geometry";
const PROPERTIES: &str = "properties";

#[derive(Debug)]
struct Feature {
    field: String,
}

/// Parses `geojson-feature`: `field`, which gets the geometry.
///
/// # Errors
///
/// OpenSearch's `parse_exception` when there is no `field`.
pub fn feature(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.string("field")?;
    Ok(Box::new(Feature { field }))
}

impl Step for Feature {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let (properties, geometry) = read(doc.ctx())?;
        doc.remove(TYPE)?;
        // A name can lead into another one's value, so their order counts.
        for (name, value) in java_hash::copied(&properties) {
            doc.set(name, value.clone())?;
        }
        if doc.has(PROPERTIES) {
            doc.remove(PROPERTIES)?;
        }
        doc.set(&self.field, geometry.into())?;
        doc.remove(GEOMETRY)?;
        Ok(Flow::Continue)
    }
}

type Object = Map<String, Value>;

/// The properties and the geometry of the feature that `document` is.
fn read(document: &Object) -> Result<(Object, Object), IndexError> {
    let refused = |why: String| Err(IndexError::illegal_argument(why));
    let kind = match document.get(TYPE) {
        None | Some(Value::Null) => return refused("type cannot be null".to_owned()),
        Some(kind) => java::to_string(kind),
    };
    if !kind.eq_ignore_ascii_case("feature") {
        return refused(format!(
            "Unknown type [ {kind} ], expected type [ Feature ]"
        ));
    }
    let Some(geometry) = object(document, GEOMETRY)? else {
        return refused(format!("key: {GEOMETRY} cannot be null"));
    };
    let properties = object(document, PROPERTIES)?.unwrap_or_default();
    Ok((properties, geometry))
}

/// The object `key` of `document`.
fn object(document: &Object, key: &str) -> Result<Option<Object>, IndexError> {
    match document.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(object)) => Ok(Some(object.clone())),
        Some(other) => Err(IndexError::illegal_argument(format!(
            "key: {key} is not an instance of type Map but of type [ {} ]",
            java::type_name(other)
        ))),
    }
}

#[cfg(test)]
mod tests;
