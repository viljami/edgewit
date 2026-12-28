//! The lines of a `_bulk` body, one at a time.

use serde_json::{Map, Value};

use super::{Action, Operation, Payload, line::ActionLine};
use crate::{
    error::{ErrorKind, IndexError},
    id,
    if_match::{self, IfMatch},
    json_tree::{self, Field},
    search::{given, source::SourceFilter},
    update::{Given, UpdateRequest},
};

/// The metadata of an action line.
#[derive(Debug, Default)]
struct Metadata {
    index: Option<String>,
    id: Option<String>,
    pipeline: Option<String>,
    routing: Option<String>,
    if_match: IfMatch,
    /// `op_type` is `create`.
    creates: bool,
    alias_only: Option<bool>,
    retry_on_conflict: i64,
    source: Option<SourceFilter>,
}

/// Turns NDJSON lines into operations, one line at a time.
#[derive(Debug)]
pub struct Parser {
    default_index: Option<String>,
    /// The request's `routing`, for action lines that give none.
    default_routing: Option<String>,
    /// The request's `_source`, for updates that have none.
    default_source: Option<SourceFilter>,
    /// The request's `require_alias`, for action lines that give none.
    alias_only: bool,
    line: usize,
    /// An action line waiting for its source line.
    pending: Option<(Action, Metadata)>,
}

impl Parser {
    /// A parser for `POST /_bulk` (`default_index` `None`) or `POST /{index}/_bulk`.
    #[must_use]
    pub fn new(default_index: Option<String>) -> Self {
        Self {
            default_index,
            default_routing: None,
            default_source: None,
            alias_only: false,
            line: 0,
            pending: None,
        }
    }

    /// The parser with the request's `routing` for action lines that give none (ADR 0097).
    #[must_use]
    pub fn with_routing(mut self, routing: Option<String>) -> Self {
        self.default_routing = routing.filter(|routing| !routing.is_empty());
        self
    }

    /// The parser with what the request asks to see of the documents that updates leave.
    #[must_use]
    pub fn with_source(mut self, source: Option<SourceFilter>) -> Self {
        self.default_source = source;
        self
    }

    /// The parser with the request's `require_alias` for action lines that give none.
    #[must_use]
    pub fn with_alias_only(mut self, alias_only: bool) -> Self {
        self.alias_only = alias_only;
        self
    }

    /// Reads the next line (without its `\n`). Returns the operation it completes, if any.
    ///
    /// # Errors
    ///
    /// OpenSearch's request-level errors: a malformed action line, an unknown action or metadata field, a missing
    /// index, an id over 512 bytes, or an update body it cannot parse. The whole request fails with them.
    pub fn line(&mut self, text: &str) -> Result<Option<Operation>, IndexError> {
        self.line += 1;
        if let Some((action, metadata)) = self.pending.take() {
            return self.complete(action, metadata, text).map(Some);
        }
        if text.trim().is_empty() {
            return Ok(None);
        }
        let (action, metadata) = self.action(text)?;
        if action == Action::Delete {
            return self.complete(action, metadata, "").map(Some);
        }
        self.pending = Some((action, metadata));
        Ok(None)
    }

    /// Reads the next line when it is not valid UTF-8; `byte` is its first invalid byte.
    ///
    /// # Errors
    ///
    /// OpenSearch refuses a `_bulk` document source per item, but fails the whole request on an action/metadata or
    /// update line that is not valid UTF-8. This mirrors that: a source line becomes an operation that fails to parse
    /// on its own, and any other line fails the whole request.
    pub fn invalid_utf8_line(&mut self, byte: u8) -> Result<Option<Operation>, IndexError> {
        self.line += 1;
        match self.pending.take() {
            Some((action @ (Action::Index | Action::Create), metadata)) => {
                let mut operation = self.complete(action, metadata, "")?;
                operation.payload = Payload::NotUtf8(byte);
                Ok(Some(operation))
            }
            _ => Err(IndexError::of(
                ErrorKind::JsonParseException,
                format!("Invalid UTF-8 start byte 0x{byte:02x}"),
            )),
        }
    }

    fn action(&self, text: &str) -> Result<(Action, Metadata), IndexError> {
        let line = self.line;
        let first = serde_json::from_str::<ActionLine>(text).map_err(|err| {
            IndexError::of(
                ErrorKind::JsonParseException,
                format!("failed to parse action/metadata line [{line}]: {err}"),
            )
        })?;
        let (name, metadata) = match first {
            ActionLine::First(name, metadata) => (name, metadata),
            ActionLine::Empty => {
                return Err(IndexError::illegal_argument(format!(
                    "Malformed action/metadata line [{line}], expected FIELD_NAME but found [END_OBJECT]"
                )));
            }
            ActionLine::Other(token) => {
                return Err(IndexError::illegal_argument(format!(
                    "Malformed action/metadata line [{line}], expected START_OBJECT but found [{token}]"
                )));
            }
        };
        let Some(action) = Action::named(&name) else {
            return Err(IndexError::illegal_argument(format!(
                "Malformed action/metadata line [{line}], expected one of [create, delete, index, update] but \
                 found [{name}]"
            )));
        };
        let Value::Object(metadata) = metadata else {
            return Err(IndexError::illegal_argument(format!(
                "Malformed action/metadata line [{line}], expected START_OBJECT or END_OBJECT but found [{}]",
                token(&metadata)
            )));
        };
        Ok((action, self.metadata(metadata, text)?))
    }

    fn metadata(&self, metadata: Map<String, Value>, line: &str) -> Result<Metadata, IndexError> {
        let mut out = Metadata::default();
        for (key, value) in metadata {
            if key == "_source" {
                out.source = self.source(&value, line)?;
                continue;
            }
            let text = match value {
                Value::Null => continue,
                Value::Array(_) | Value::Object(_) => return Err(self.not_simple(&key, &value)),
                Value::String(ref text) => text.clone(),
                ref other => other.to_string(),
            };
            match key.as_str() {
                "_index" => out.index = Some(text),
                "_id" => out.id = Some(text),
                "pipeline" => out.pipeline = Some(text),
                "routing" => out.routing = Some(text),
                "op_type" => out.creates = text == "create",
                "version_type" => out.if_match.version.set_type(&text)?,
                "version" => out.if_match.version.set_version(if_match::long(&value)?),
                "if_seq_no" => out.if_match.set_seq_no(if_match::long(&value)?)?,
                "if_primary_term" => out.if_match.set_primary_term(if_match::long(&value)?)?,
                "retry_on_conflict" => out.retry_on_conflict = if_match::long(&value)?,
                "require_alias" => out.alias_only = Some(flag(line, &key)?),
                _ => {
                    return Err(IndexError::illegal_argument(format!(
                        "Action/metadata line [{}] contains an unknown parameter [{key}]",
                        self.line
                    )));
                }
            }
        }
        Ok(out)
    }

    /// The `_source` of an action line, whose `value` was read from `line`; `None` for `null`.
    fn source(&self, value: &Value, line: &str) -> Result<Option<SourceFilter>, IndexError> {
        match value {
            Value::Null => return Ok(None),
            Value::Array(_) => return Err(self.not_simple("_source", value)),
            _ => {}
        }
        let field = metadata_field(line, "_source")?;
        field.as_ref().map(SourceFilter::parse).transpose()
    }

    fn not_simple(&self, key: &str, value: &Value) -> IndexError {
        IndexError::illegal_argument(format!(
            "Malformed action/metadata line [{}], expected a simple value for field [{key}] but found [{}]",
            self.line,
            token(value)
        ))
    }

    fn complete(
        &self,
        action: Action,
        metadata: Metadata,
        source: &str,
    ) -> Result<Operation, IndexError> {
        let Metadata {
            index,
            id,
            pipeline,
            routing,
            mut if_match,
            creates,
            alias_only,
            retry_on_conflict,
            source: seen,
        } = metadata;
        if_match.alias_only = alias_only.unwrap_or(self.alias_only);
        let action = match action {
            Action::Index if creates => Action::Create,
            action => action,
        };
        let index = index
            .or_else(|| self.default_index.clone())
            .ok_or_else(|| IndexError::validation("index is missing"))?;
        let is_missing = id.as_ref().is_none_or(String::is_empty);
        if is_missing && matches!(action, Action::Update | Action::Delete) {
            return Err(IndexError::validation("id is missing"));
        }
        if let Some(id) = &id {
            id::check(id)?;
        }
        let payload = match action {
            Action::Index | Action::Create => Payload::Source(source.to_owned()),
            Action::Update if if_match.version.is_given() => {
                return Err(IndexError::illegal_argument(
                    "Update requests do not support versioning. Please use `if_seq_no` and `if_primary_term` instead",
                ));
            }
            Action::Update => {
                let given = Given {
                    if_match,
                    retry_on_conflict,
                    source: None,
                };
                let mut request = UpdateRequest::parse_with(source, given)?;
                // Unlike in `_update`, the URL counts before the body.
                if let Some(seen) = seen.or_else(|| self.default_source.clone()) {
                    request.source = Some(seen);
                }
                Payload::Update(request)
            }
            Action::Delete => Payload::None,
        };
        let if_match = if let Payload::Update(request) = &payload {
            request.if_match
        } else {
            if_match.validate(action == Action::Create, id.is_some())?;
            if id.is_some() {
                if_match
            } else {
                if_match.unnamed()
            }
        };
        Ok(Operation {
            action,
            index,
            id,
            payload,
            pipeline: pipeline.filter(|_| matches!(action, Action::Index | Action::Create)),
            routing: routing
                .filter(|routing| !routing.is_empty())
                .or_else(|| self.default_routing.clone()),
            if_match,
        })
    }

    /// Whether an action line is still waiting for its source line: OpenSearch drops it.
    #[must_use]
    pub fn is_waiting(&self) -> bool {
        self.pending.is_some()
    }
}

/// The metadata field `name` of the action line `line`.
fn metadata_field(line: &str, name: &str) -> Result<Option<Field>, IndexError> {
    let line =
        json_tree::parse(line).map_err(|why| IndexError::of(ErrorKind::JsonParseException, why))?;
    let action = line.fields().and_then(|actions| actions.first());
    let metadata = action.and_then(|action| action.value.fields());
    let mut fields = metadata.unwrap_or_default().iter();
    Ok(fields.rfind(|field| field.name == name).cloned())
}

/// The metadata field `name` of the action line `line`, which says yes or no.
fn flag(line: &str, name: &str) -> Result<bool, IndexError> {
    metadata_field(line, name)?.map_or(Ok(false), |field| given::flag(&field.value))
}

/// The parser token OpenSearch names for a value.
#[must_use]
pub fn token(value: &Value) -> &'static str {
    match value {
        Value::Null => "VALUE_NULL",
        Value::Bool(_) => "VALUE_BOOLEAN",
        Value::Number(_) => "VALUE_NUMBER",
        Value::String(_) => "VALUE_STRING",
        Value::Array(_) => "START_ARRAY",
        Value::Object(_) => "START_OBJECT",
    }
}
