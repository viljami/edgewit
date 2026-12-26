//! The lines of a `_bulk` body, one at a time.

use serde_json::{Map, Value};

use super::{Action, Operation, Payload, line::ActionLine};
use crate::{
    error::{ErrorKind, IndexError},
    id,
    if_match::{self, IfMatch},
    json_tree,
    search::source::SourceFilter,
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
                "Malformed action/metadata line [{line}], expected START_OBJECT but found [{}]",
                token(&metadata)
            )));
        };
        Ok((action, self.metadata(metadata, text)?))
    }

    fn metadata(&self, metadata: Map<String, Value>, line: &str) -> Result<Metadata, IndexError> {
        let mut out = Metadata::default();
        for (key, value) in metadata {
            let text = match &value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            match key.as_str() {
                "_index" => out.index = Some(text),
                "_id" => out.id = Some(text),
                "pipeline" => out.pipeline = Some(text),
                "routing" => out.routing = Some(text),
                "if_seq_no" | "if_primary_term" | "retry_on_conflict" => {
                    let Some(number) = self.number(&key, &value)? else {
                        continue;
                    };
                    match key.as_str() {
                        "if_seq_no" => out.if_match.set_seq_no(number)?,
                        "if_primary_term" => out.if_match.set_primary_term(number)?,
                        _ => out.retry_on_conflict = number,
                    }
                }
                "_source" => out.source = self.source(&value, line)?,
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

    /// The number `value` of the metadata field `key`; `None` for `null`.
    fn number(&self, key: &str, value: &Value) -> Result<Option<i64>, IndexError> {
        match value {
            Value::Null => Ok(None),
            Value::Array(_) | Value::Object(_) => Err(self.not_simple(key, value)),
            _ => if_match::long(value).map(Some),
        }
    }

    /// The `_source` of an action line, whose `value` was read from `line`; `None` for `null`.
    fn source(&self, value: &Value, line: &str) -> Result<Option<SourceFilter>, IndexError> {
        match value {
            Value::Null => return Ok(None),
            Value::Array(_) => return Err(self.not_simple("_source", value)),
            _ => {}
        }
        let line = json_tree::parse(line)
            .map_err(|why| IndexError::of(ErrorKind::JsonParseException, why))?;
        let action = line.fields().and_then(|actions| actions.first());
        let metadata = action.and_then(|action| action.value.fields());
        let field = metadata
            .unwrap_or_default()
            .iter()
            .rfind(|field| field.name == "_source");
        field.map(SourceFilter::parse).transpose()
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
            if_match,
            retry_on_conflict,
            source: seen,
        } = metadata;
        let index = index
            .or_else(|| self.default_index.clone())
            .ok_or_else(|| IndexError::validation("index is missing"))?;
        if let Some(id) = &id {
            id::check(id)?;
        } else if matches!(action, Action::Update | Action::Delete) {
            return Err(IndexError::validation("id is missing"));
        }
        let payload = match action {
            Action::Index | Action::Create => Payload::Source(source.to_owned()),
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
            if_match.validate(action == Action::Create)?;
            // As in OpenSearch, a generated id has no version to compare with.
            if id.is_some() {
                if_match
            } else {
                IfMatch::default()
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
