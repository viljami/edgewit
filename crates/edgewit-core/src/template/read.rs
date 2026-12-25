//! The bodies of templates, read as OpenSearch reads them: an error says at which line and column the parser stood.

use super::{IndexTemplate, body::flatten, data_stream};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{self, Field, Node},
    object_shape::{Read, Shape, at},
};

const INDEX_TEMPLATE: Shape = Shape {
    name: "index_template",
    required: &["index_patterns"],
    optional: &[
        "template",
        "composed_of",
        "priority",
        "version",
        "_meta",
        "data_stream",
        "context",
    ],
};
const COMPONENT_TEMPLATE: Shape = Shape {
    name: "component_template",
    required: &["template"],
    optional: &["version", "_meta"],
};
const TEMPLATE: Shape = Shape {
    name: "template",
    required: &[],
    optional: &["settings", "mappings", "aliases"],
};

/// Reads the body of an index template.
pub(super) fn index_template(body: &[u8]) -> Result<IndexTemplate, IndexError> {
    whole(body, &INDEX_TEMPLATE, |template, field| {
        match field.name.as_str() {
            "index_patterns" => template.index_patterns = INDEX_TEMPLATE.texts(field)?,
            "composed_of" => template.composed_of = INDEX_TEMPLATE.texts(field)?,
            "priority" => {
                let priority = u64::try_from(INDEX_TEMPLATE.long(field)?).map_err(|_| {
                    let why = IndexError::validation("index template priority must be >= 0");
                    at(field.value.pos, why)
                })?;
                template.priority = Some(priority);
            }
            "data_stream" => {
                let timestamp = data_stream::parse(&field.value);
                template.data_stream = Some(timestamp.map_err(|error| at(field.value.pos, error))?);
            }
            _ => shared(&INDEX_TEMPLATE, template, field)?,
        }
        Ok(())
    })
}

/// Reads the body of a component template.
pub(super) fn component_template(body: &[u8]) -> Result<IndexTemplate, IndexError> {
    whole(body, &COMPONENT_TEMPLATE, |template, field| {
        shared(&COMPONENT_TEMPLATE, template, field)
    })
}

fn whole(
    body: &[u8],
    shape: &Shape,
    read: impl Fn(&mut IndexTemplate, &Field) -> Read<()>,
) -> Result<IndexTemplate, IndexError> {
    let node = json_tree::parse(&String::from_utf8_lossy(body)).map_err(|error| {
        let why = format!("failed to parse the request body: {error}");
        IndexError::of(ErrorKind::JsonParseException, why)
    })?;
    let read = shape.read(&node, read, |_| Ok(()));
    read.map(|(template, ())| template)
        .map_err(|stopped| *stopped.error)
}

/// Reads a part that both kinds of templates have.
fn shared(shape: &Shape, template: &mut IndexTemplate, field: &Field) -> Read<()> {
    match field.name.as_str() {
        "template" => {
            shape.object(field)?;
            let parts = parts(&field.value).map_err(|why| shape.failed(field, why))?;
            template.settings = parts.settings;
            template.mappings = parts.mappings;
            template.aliases = parts.aliases;
        }
        "version" => {
            let version = u64::try_from(shape.long(field)?).map_err(|_| {
                let why = IndexError::validation("the version of a template must be >= 0");
                at(field.value.pos, why)
            })?;
            template.version = Some(version);
        }
        "_meta" => template.meta = Some(shape.object(field)?),
        _ => return Err(shape.unknown(field)),
    }
    Ok(())
}

/// The settings, mappings and aliases of a template, not yet checked.
fn parts(node: &Node) -> Read<IndexTemplate> {
    let read = |template: &mut IndexTemplate, field: &Field| {
        let value = match field.name.as_str() {
            "settings" | "mappings" | "aliases" => TEMPLATE.object(field)?,
            _ => return Err(TEMPLATE.unknown(field)),
        };
        match field.name.as_str() {
            "settings" => template.settings = Some(flatten(&value)),
            "mappings" => template.mappings = Some(value),
            _ => template.aliases = value.as_object().cloned(),
        }
        Ok(())
    };
    let (template, ()) = TEMPLATE.read(node, read, |_| Ok(()))?;
    Ok(template)
}
