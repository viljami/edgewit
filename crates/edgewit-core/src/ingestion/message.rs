//! What a message says: which document it writes or deletes. The index's `mapper_type` tells where it says so.

use std::collections::BTreeMap;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::{Map, Value, value::RawValue};
use sha2::{Digest, Sha256};

use crate::{
    bulk::{Action, Operation, Payload},
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
    id,
    if_match::IfMatch,
    if_version::IfVersion,
    settings::ingestion::{Ingestion, check},
};

/// One message of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Message<'a> {
    /// The shard that reads it.
    pub shard: u32,
    /// Its offset or sequence number.
    pub number: &'a str,
    /// In milliseconds since 1970.
    pub timestamp: i64,
    pub payload: Option<&'a [u8]>,
}

/// Why a message writes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// It is not of the form that the mapper reads.
    Unreadable(IndexError),
    /// It has that form, but does not say what to write.
    Invalid(IndexError),
    /// It says what cannot be done.
    Refused(IndexError),
    /// It deletes a document that it does not name, which changes nothing.
    Nameless,
}

/// The write to `index` that `message` asks for.
///
/// # Errors
///
/// It asks for none, or cannot be read.
pub fn read(index: &IndexMeta, message: &Message<'_>) -> Result<Operation, Fault> {
    let settings = &index.settings.ingestion;
    let none = || Fault::Unreadable(IndexError::parse("the message has no payload"));
    let payload = message.payload.ok_or_else(none)?;
    let write = match settings.mapper().to_lowercase().as_str() {
        "raw_payload" => raw(message, payload),
        "field_mapping" => mapped(settings, payload),
        _ => enveloped(payload),
    }?;
    if write.action == Action::Delete && write.id.is_none() {
        return Err(Fault::Nameless);
    }
    let id = write.id.unwrap_or_else(|| made(settings, message, payload));
    id::check(&id).map_err(Fault::Refused)?;
    Ok(Operation {
        action: write.action,
        index: index.name.clone(),
        id: Some(id),
        payload: write.source.map_or(Payload::None, Payload::Source),
        pipeline: None,
        routing: None,
        if_match: IfMatch::at(write.version),
    })
}

/// What a mapper finds in a message.
struct Write {
    action: Action,
    id: Option<String>,
    version: IfVersion,
    source: Option<String>,
}

/// The first value of `payload`, as OpenSearch reads one.
fn first<'a, T: Deserialize<'a>>(payload: &'a [u8]) -> Result<T, Fault> {
    let unreadable =
        |why: String| Fault::Unreadable(IndexError::of(ErrorKind::ParseException, why));
    let mut values = serde_json::Deserializer::from_slice(payload).into_iter();
    let first = values.next();
    first
        .ok_or_else(|| unreadable("the message is empty".to_owned()))?
        .map_err(|why| unreadable(why.to_string()))
}

/// The mapper `raw_payload`: the message is the document.
fn raw(message: &Message<'_>, payload: &[u8]) -> Result<Write, Fault> {
    let source: &RawValue = first(payload)?;
    if !is_object(source) {
        let why = "the message is no JSON object";
        return Err(Fault::Unreadable(IndexError::parse(why)));
    }
    Ok(Write {
        action: Action::Index,
        id: Some(format!("{}-{}", message.shard, message.number)),
        version: IfVersion::default(),
        source: Some(source.get().to_owned()),
    })
}

/// The mapper `default`: `{"_id": "1", "_op_type": "index", "_version": "2", "_source": {…}}`.
fn enveloped(payload: &[u8]) -> Result<Write, Fault> {
    let parts: BTreeMap<String, &RawValue> = first(payload)?;
    let text = |name: &str| -> Option<Result<String, IndexError>> {
        let raw = parts.get(name)?.get();
        let why = || IndexError::illegal_argument(format!("[{name}] of the message is no string"));
        Some(serde_json::from_str(raw).map_err(|_| why()))
    };
    let action = match text("_op_type").transpose().map_err(Fault::Invalid)? {
        None => Action::Index,
        Some(name) => action(&name)?,
    };
    let id = text("_id").transpose().map_err(Fault::Refused)?;
    let version = match text("_version").transpose().map_err(Fault::Refused)? {
        None => IfVersion::default(),
        Some(version) => external(&version).map_err(Fault::Refused)?,
    };
    let source = if action == Action::Delete {
        None
    } else {
        let missing = |why| Fault::Invalid(IndexError::illegal_argument(why));
        let source = parts.get("_source");
        let source = source.ok_or_else(|| missing("[_source] of the message is missing"))?;
        if !is_object(source) {
            return Err(missing("[_source] of the message is no object"));
        }
        Some(source.get().to_owned())
    };
    Ok(Write {
        action,
        id,
        version,
        source,
    })
}

/// The action that a message names `name`.
fn action(name: &str) -> Result<Action, Fault> {
    let refused = |why: String| IndexError::illegal_argument(why);
    match name.to_lowercase().as_str() {
        "index" => Ok(Action::Index),
        "create" => Ok(Action::Create),
        "delete" => Ok(Action::Delete),
        "update" => Err(Fault::Invalid(refused("Unsupported operation".to_owned()))),
        _ => Err(Fault::Refused(refused(format!(
            "opType must be 'create', 'index', 'update' or 'delete', found: [{name}]"
        )))),
    }
}

/// The mapper `field_mapping`: the message is the document, but for the fields that the settings name.
fn mapped(settings: &Ingestion, payload: &[u8]) -> Result<Write, Fault> {
    let mut document: Map<String, Value> = first(payload)?;
    let mut take = |setting: &str| -> Result<Option<(String, Option<String>)>, Fault> {
        let Some(field) = settings.mapper_setting(setting) else {
            return Ok(None);
        };
        let value = document.remove(field);
        let value = value.map(|value| scalar(field, &value)).transpose()?;
        Ok(Some((field.to_owned(), value)))
    };
    let present = |setting: &str, taken: Option<(String, Option<String>)>| match taken {
        None => Ok(None),
        Some((field, Some(value))) => Ok(Some((field, value))),
        Some((field, None)) => Err(unreadable(format!(
            "configured {setting} [{field}] is missing from the message"
        ))),
    };
    let id = present(check::ID_FIELD, take(check::ID_FIELD)?)?;
    let version = present(check::VERSION_FIELD, take(check::VERSION_FIELD)?)?;
    let kind = take(check::OP_TYPE_FIELD)?.and_then(|(_, value)| value);
    let id = match id {
        Some((field, id)) if id.is_empty() => {
            return Err(unreadable(format!("field [{field}] has an empty value")));
        }
        id => id.map(|(_, id)| id),
    };
    let version = match version {
        None => IfVersion::default(),
        Some((field, version)) => external(&version).map_err(|_| {
            unreadable(format!(
                "version_field [{field}] must be a numeric value, but found: {version}"
            ))
        })?,
    };
    let is = |setting| kind.is_some() && settings.mapper_setting(setting) == kind.as_deref();
    let action = if is(check::DELETE_VALUE) {
        Action::Delete
    } else if is(check::CREATE_VALUE) {
        Action::Create
    } else {
        Action::Index
    };
    Ok(Write {
        action,
        id,
        version,
        source: (action != Action::Delete).then(|| Value::Object(document).to_string()),
    })
}

fn unreadable(why: String) -> Fault {
    Fault::Unreadable(IndexError::illegal_argument(why))
}

/// The one value of `field`, as a text.
fn scalar(field: &str, value: &Value) -> Result<String, Fault> {
    let text = match value {
        Value::String(text) => text.trim().to_owned(),
        Value::Number(_) | Value::Bool(_) => value.to_string(),
        Value::Null => return Err(unreadable(format!("field [{field}] has a null value"))),
        Value::Array(_) | Value::Object(_) => {
            return Err(unreadable(format!(
                "field [{field}] must be a scalar value (string, number, or boolean)"
            )));
        }
    };
    Ok(text)
}

/// The condition that the document is older than `version`, which the source counts.
fn external(version: &str) -> Result<IfVersion, IndexError> {
    let number = version
        .parse()
        .map_err(|_| IndexError::number_format(version))?;
    let mut condition = IfVersion::default();
    condition.set_version(number);
    condition.set_type("external")?;
    condition.validate()?;
    Ok(condition)
}

fn is_object(value: &RawValue) -> bool {
    value.get().starts_with('{')
}

/// The id of the document of a message that names none. It is the same each time the message is read, so a message that is
/// read twice, as after a crash, writes one document. Another message has another, also in a topic that is made again.
fn made(settings: &Ingestion, message: &Message<'_>, payload: &[u8]) -> String {
    let mut hash = Sha256::new();
    let stream = settings.param("topic").or(settings.param("stream"));
    hash.update(stream.unwrap_or_default());
    hash.update([0]);
    hash.update(message.shard.to_be_bytes());
    hash.update(message.number);
    hash.update([0]);
    hash.update(message.timestamp.to_be_bytes());
    hash.update(payload);
    URL_SAFE_NO_PAD.encode(&hash.finalize()[..15])
}

#[cfg(test)]
mod tests;
