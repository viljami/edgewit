//! The copies that a script changes (ADR 0486).

use serde_json::Value;

use crate::{
    bulk::{Action, Operation, Payload},
    error::IndexError,
    if_version::{IfVersion, NOT_INTERNAL},
    painless::{Changed, Definition, Hit, change},
};

/// Where the document of a copy is from.
#[derive(Debug, Clone)]
pub struct Origin {
    pub index: String,
    pub routing: Option<String>,
    pub version: Option<u64>,
}

/// `copies` as `script` leaves them, if there is one, and how many it leaves out.
///
/// # Errors
///
/// Those of the script, which end the whole request, as in OpenSearch.
pub fn scripted(
    script: Option<&Definition>,
    copies: Vec<(Origin, Operation)>,
) -> Result<(Vec<Operation>, u64), IndexError> {
    let Some(script) = script else {
        let operations = copies.into_iter().map(|(_, operation)| operation);
        return Ok((operations.collect(), 0));
    };
    let mut noops = 0;
    let mut operations = Vec::with_capacity(copies.len());
    for (origin, operation) in copies {
        match one(script, &origin, operation)? {
            Some(operation) => operations.push(operation),
            None => noops += 1,
        }
    }
    let versions = operations.iter().filter(|operation| {
        let version = operation.if_match.version;
        !version.is_external() && version.is_explicit()
    });
    let refused: Vec<String> = versions.map(|_| NOT_INTERNAL.to_owned()).collect();
    if !refused.is_empty() {
        return Err(IndexError::validations(&refused));
    }
    Ok((operations, noops))
}

fn one(
    script: &Definition,
    origin: &Origin,
    mut operation: Operation,
) -> Result<Option<Operation>, IndexError> {
    let Payload::Source(source) = &operation.payload else {
        return Ok(Some(operation));
    };
    let hit = Hit {
        index: &origin.index,
        id: operation.id.as_deref().unwrap_or_default(),
        routing: origin.routing.as_deref(),
        version: origin
            .version
            .filter(|_| operation.if_match.version.is_external()),
        source,
    };
    let (changed, moved) = change(script, &hit)?;
    operation.index = moved.index(operation.index)?;
    if let Some(id) = moved.id {
        operation.id = id;
    }
    if let Some(routing) = moved.routing {
        operation.routing = routing;
    }
    if let Some(version) = moved.version {
        operation.if_match.version.replace(version);
    }
    match changed {
        Changed::Nothing => return Ok(None),
        Changed::Deleted => {
            operation.action = Action::Delete;
            operation.payload = Payload::None;
            operation.pipeline = None;
            operation.if_match.version = IfVersion::default();
        }
        Changed::Written(source) => {
            let source =
                source.map_or_else(String::new, |source| Value::Object(source).to_string());
            operation.payload = Payload::Source(source);
        }
    }
    Ok(Some(operation))
}
