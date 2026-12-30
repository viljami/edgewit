//! `POST /{index}/_update/{id}` (spec §5): the request body, and the change it makes to the current document.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/update-document/>

use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use serde_json::{Map, Value, value::RawValue};

use crate::{
    data_stream::{self, Op},
    document::{self, Routed, Rules},
    error::{ErrorKind, IndexError},
    if_match::{self, IfMatch},
    json_tree::{self, Field, Pos},
    painless::{self, Definition},
    scripts::Scripts,
    search::{params::not_a_flag, source::SourceFilter},
    shard::Change,
    store::StoredDoc,
    suggest,
};

/// A parsed update request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateRequest {
    pub doc: Option<Map<String, Value>>,
    pub upsert: Option<Map<String, Value>>,
    pub doc_as_upsert: bool,
    pub detect_noop: bool,
    /// The version of the document the update was made from (ADR 0105).
    pub if_match: IfMatch,
    /// What changes the document in place of `doc` (ADR 0486).
    pub script: Option<Definition>,
    /// Whether the script also makes the document that is not there yet, out of `upsert`.
    pub scripted_upsert: bool,
    /// What to show of the document that the update leaves; nothing without one.
    pub source: Option<SourceFilter>,
    made: Made,
}

/// What an update is given outside of its body: in the URL, or on the action line of a `_bulk`.
#[derive(Debug, Clone, Default)]
pub struct Given {
    pub if_match: IfMatch,
    pub retry_on_conflict: i64,
    pub source: Option<SourceFilter>,
}

/// What `body` starts with when it is a list or a single value instead of an object.
fn no_object(body: &str) -> Option<&'static str> {
    if body.trim_start().starts_with('{') {
        return None;
    }
    let value: Value = serde_json::from_str(body).ok()?;
    Some(crate::bulk::token(&value))
}

impl UpdateRequest {
    /// Parses the body with OpenSearch's `UpdateRequest` rules and errors (positions are 1-based line:column).
    ///
    /// # Errors
    ///
    /// `parse_exception` for an empty body, `json_parse_exception` for one that is not a JSON object,
    /// `x_content_parse_exception` for an unknown field or a value of the wrong type,
    /// `action_request_validation_exception` for one without `doc` or `script`, or with both.
    pub fn parse(body: &str) -> Result<Self, IndexError> {
        Self::parse_with(body, Given::default())
    }

    /// [`UpdateRequest::parse`] with what is `given` outside the body. The body's own `_source` replaces the given one,
    /// and its condition the given one field by field. Edgewit runs a document's updates one after the other, so no retry is ever
    /// needed; a conditional update that asks for them is refused as in OpenSearch.
    ///
    /// # Errors
    ///
    /// Those of [`UpdateRequest::parse`], and of a condition that is incomplete or not allowed here.
    pub fn parse_with(body: &str, given: Given) -> Result<Self, IndexError> {
        if body.is_empty() {
            return Err(IndexError::parse("request body is required"));
        }
        let json_error = |err: serde_json::Error| {
            IndexError::of(
                ErrorKind::JsonParseException,
                format!("failed to parse the update request: {err}"),
            )
        };
        if let Some(token) = no_object(body) {
            let why = format!("[1:1] [UpdateRequest] Expected START_OBJECT but was: {token}");
            return Err(IndexError::of(ErrorKind::XContentParseException, why));
        }
        let Fields(fields) = serde_json::from_str(body).map_err(json_error)?;
        let mut request = Self {
            detect_noop: true,
            if_match: given.if_match,
            source: given.source,
            ..Self::default()
        };
        for (key, raw) in fields {
            let value: Value = serde_json::from_str(raw.get()).map_err(json_error)?;
            let at = |offset: usize| position(body, offset);
            let found = crate::bulk::token(&value);
            let wrong_type = || {
                IndexError::of(
                    ErrorKind::XContentParseException,
                    format!(
                        "[{}] [UpdateRequest] {key} doesn't support values of type: {}",
                        at(offset_in(body, raw)),
                        found
                    ),
                )
            };
            let not_parsed = || {
                IndexError::of(
                    ErrorKind::XContentParseException,
                    format!(
                        "[{}] [UpdateRequest] failed to parse field [{key}]",
                        at(offset_in(body, raw))
                    ),
                )
            };
            match key.as_str() {
                "doc" => request.doc = Some(object(value).ok_or_else(wrong_type)?),
                "upsert" => request.upsert = Some(object(value).ok_or_else(wrong_type)?),
                "doc_as_upsert" | "detect_noop" | "scripted_upsert" => {
                    let flag = boolean(&value).ok_or_else(|| match &value {
                        Value::String(text) => not_parsed().with_caused_by(not_a_flag(text)),
                        _ => not_parsed(),
                    })?;
                    match key.as_str() {
                        "doc_as_upsert" => request.doc_as_upsert = flag,
                        "detect_noop" => request.detect_noop = flag,
                        _ => request.scripted_upsert = flag,
                    }
                }
                "if_seq_no" | "if_primary_term" => {
                    if !(value.is_number() || value.is_string()) {
                        return Err(wrong_type());
                    }
                    if_match::long(&value)
                        .and_then(|number| match key.as_str() {
                            "if_seq_no" => request.if_match.set_seq_no(number),
                            _ => request.if_match.set_primary_term(number),
                        })
                        .map_err(|cause| not_parsed().with_caused_by(cause))?;
                }
                "_source" => match &value {
                    Value::Null | Value::Number(_) => return Err(wrong_type()),
                    _ => request.source = Some(source(body)?),
                },
                "script" => match &value {
                    Value::String(_) | Value::Object(_) => request.script = script(body)?,
                    _ => return Err(wrong_type()),
                },
                _ => {
                    return Err(IndexError::of(
                        ErrorKind::XContentParseException,
                        format!(
                            "[{}] [UpdateRequest] unknown field [{key}]{}",
                            at(key_offset(body, offset_in(body, raw))),
                            suggest::did_you_mean(&key, &suggest::known::object("UpdateRequest"))
                        ),
                    ));
                }
            }
        }
        request.validate(given.retry_on_conflict)?;
        Ok(request)
    }

    /// OpenSearch's checks of a request that parses, all failures in one error.
    fn validate(&self, retry_on_conflict: i64) -> Result<(), IndexError> {
        let mut failures: Vec<String> = self.if_match.failure().into_iter().collect();
        if self.if_match.is_conditional() {
            let refused = [
                (
                    retry_on_conflict > 0,
                    "compare and write operations can not be retried",
                ),
                (
                    self.doc_as_upsert,
                    "compare and write operations can not be used with upsert",
                ),
                (
                    self.upsert.is_some(),
                    "upsert requests don't support `if_seq_no` and `if_primary_term`",
                ),
            ];
            failures.extend(
                refused
                    .iter()
                    .filter(|(applies, _)| *applies)
                    .map(|(_, failure)| (*failure).to_owned()),
            );
        }
        let (doc, script) = (self.doc.is_some(), self.script.is_some());
        if !script && !doc {
            failures.push("script or doc is missing".to_owned());
        }
        if script && doc {
            failures.push("can't provide both script and doc".to_owned());
        }
        if !doc && self.doc_as_upsert {
            failures.push("doc must be specified if doc_as_upsert is enabled".to_owned());
        }
        if failures.is_empty() {
            return Ok(());
        }
        Err(IndexError::validations(&failures))
    }

    /// The change this update makes to document `id`, currently `current`, checked against `rules`.
    ///
    /// # Errors
    ///
    /// `document_missing_exception` (naming `index` and `index_uuid`) when there is no document and no upsert, or
    /// `illegal_argument_exception` for an upsert into a data stream's backing index, or
    /// the errors of [`document::check`] for the document that would be stored.
    pub fn change(
        &self,
        rules: &Rules<'_>,
        id: &str,
        current: Option<&StoredDoc>,
        index: &str,
        index_uuid: &str,
    ) -> Result<Change, IndexError> {
        let as_it_is = |document| Ok(Some(document));
        self.change_through(rules, (id, current), (index, index_uuid), as_it_is)
    }

    /// [`UpdateRequest::change`] with what `pipelines` leave of the document that would be stored; nothing is written
    /// when they leave none. Only what they leave is checked, and an update that changes nothing asks no pipeline.
    ///
    /// # Errors
    ///
    /// Those of [`UpdateRequest::change`], and of `pipelines`.
    pub fn change_through(
        &self,
        rules: &Rules<'_>,
        (id, current): (&str, Option<&StoredDoc>),
        (index, index_uuid): (&str, &str),
        pipelines: impl FnOnce(Map<String, Value>) -> Result<Option<Map<String, Value>>, IndexError>,
    ) -> Result<Change, IndexError> {
        let left = |rules: &Rules<'_>, document| {
            let Some(document) = pipelines(document)? else {
                return Ok(Change::Noop);
            };
            document::check(rules, id, &document)?;
            Ok(Change::Index(Value::Object(document).to_string()))
        };
        let doc = self.doc.clone().unwrap_or_default();
        let Some(current) = current else {
            if let (Some(script), Some(upsert), true) =
                (&self.script, &self.upsert, self.scripted_upsert)
            {
                let made = match self.made.of(None) {
                    Some(made) => Some(made),
                    None => scripted::made(script, upsert)?,
                };
                let Some(made) = made else {
                    return Ok(Change::Noop);
                };
                self.made.keep(None, &made);
                return left(rules, made);
            }
            let inserted = match (&self.upsert, self.doc_as_upsert) {
                (Some(upsert), _) => upsert.clone(),
                (None, true) => doc,
                (None, false) => return Err(IndexError::document_missing(id, index, index_uuid)),
            };
            if let Some(backing) = rules.data_stream {
                data_stream::check_backing(&backing.stream, Op::Create)?;
            }
            return left(rules, inserted);
        };
        if !rules.mappings.source.enabled {
            return Err(IndexError::source_missing(id, index, index_uuid));
        }
        let rules = match (rules.routed, &current.routing) {
            (Routed::By(_), Some(routing)) => rules.routed_by(Some(routing)),
            _ => *rules,
        };
        if let Some(script) = &self.script {
            let seq_no = Some(current.seq_no);
            if let Some(made) = self.made.of(seq_no) {
                return left(&rules, made);
            }
            return Ok(match scripted::changed(script, current, (index, id))? {
                Changed::Document(document) => {
                    self.made.keep(seq_no, &document);
                    left(&rules, document)?
                }
                Changed::Deleted => Change::Delete,
                Changed::Nothing => Change::Noop,
            });
        }
        let original = document::stored(&current.source)?;
        let mut merged = original.clone();
        merge(&mut merged, doc);
        if self.detect_noop && merged == original {
            return Ok(Change::Noop);
        }
        left(&rules, merged)
    }

    /// Looks the script of this update up among `scripts` if it is a stored one.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the scripts cannot be read.
    pub fn find_script(&mut self, scripts: &Scripts) -> Result<(), IndexError> {
        self.script
            .as_mut()
            .map_or(Ok(()), |script| script.find(scripts))
    }

    /// The document that an update in a `_bulk` gives to pipelines, as in OpenSearch: what it inserts when there is none
    /// yet, whether there is one or not. A `doc` alone gives none.
    pub fn inserted(&mut self) -> Option<&mut Map<String, Value>> {
        match &mut self.upsert {
            Some(upsert) => Some(upsert),
            None => self.doc.as_mut().filter(|_| self.doc_as_upsert),
        }
    }

    /// `body`, the one of this request, with the documents that the request has now.
    #[must_use]
    pub fn rewritten(&self, body: &[u8]) -> Option<String> {
        let mut body: Map<String, Value> = serde_json::from_slice(body).ok()?;
        for (name, document) in [("doc", &self.doc), ("upsert", &self.upsert)] {
            if let Some(document) = document {
                body.insert(name.to_owned(), Value::Object(document.clone()));
            }
        }
        Some(Value::Object(body).to_string())
    }
}

/// The `_source` of an update's `body`.
fn source(body: &str) -> Result<SourceFilter, IndexError> {
    let filter = field(body, "_source", |field| {
        SourceFilter::parse(field)
            .map_err(|why| (why.position().unwrap_or(field.value.end), Box::new(why)))
    })?;
    Ok(filter.unwrap_or_default())
}

/// The `script` of an update's `body`.
fn script(body: &str) -> Result<Option<Definition>, IndexError> {
    field(body, "script", |field| {
        painless::read(&field.value).map_err(|why| (why.at, why.error))
    })
}

/// The field `name` of an update's `body`, as `read` reads it or says where it cannot.
fn field<T>(
    body: &str,
    name: &str,
    read: impl Fn(&Field) -> Result<T, (Pos, Box<IndexError>)>,
) -> Result<Option<T>, IndexError> {
    let body =
        json_tree::parse(body).map_err(|why| IndexError::of(ErrorKind::JsonParseException, why))?;
    let mut fields = body.fields().unwrap_or_default().iter();
    let Some(field) = fields.rfind(|field| field.name == name) else {
        return Ok(None);
    };
    read(field).map(Some).map_err(|(at, why)| {
        let what = format!("failed to parse field [{name}]");
        IndexError::x_content(at, "UpdateRequest", &what, Some(*why))
    })
}

/// Merges `doc` into `target` as OpenSearch does: objects merge key by key, anything else replaces.
fn merge(target: &mut Map<String, Value>, doc: Map<String, Value>) {
    for (key, value) in doc {
        match (target.get_mut(&key), value) {
            (Some(Value::Object(existing)), Value::Object(update)) => merge(existing, update),
            (_, value) => {
                target.insert(key, value);
            }
        }
    }
}

fn object(value: Value) -> Option<Map<String, Value>> {
    match value {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

/// A boolean, or its text, as OpenSearch's parser accepts it.
fn boolean(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(flag) => Some(*flag),
        Value::String(text) if text == "true" => Some(true),
        Value::String(text) if text == "false" => Some(false),
        _ => None,
    }
}

/// The byte offset of `raw`, a slice borrowed from `body`.
fn offset_in(body: &str, raw: &RawValue) -> usize {
    (raw.get().as_ptr() as usize).saturating_sub(body.as_ptr() as usize)
}

/// The byte offset of the key whose value starts at `value_offset`: back over `:`, whitespace and the quoted key.
fn key_offset(body: &str, value_offset: usize) -> usize {
    let before = &body[..value_offset];
    let colon = before.rfind(':').unwrap_or(0);
    let closing = before[..colon].rfind('"').unwrap_or(0);
    before[..closing].rfind('"').unwrap_or(0)
}

/// `line:column` of a byte offset, both 1-based, the column counted in characters.
fn position(body: &str, offset: usize) -> String {
    let before = &body[..offset.min(body.len())];
    let line = before.matches('\n').count() + 1;
    let line_start = before.rfind('\n').map_or(0, |newline| newline + 1);
    let column = before[line_start..].chars().count() + 1;
    format!("{line}:{column}")
}

/// A JSON object's fields in document order, each value still raw so its position is known.
struct Fields<'a>(Vec<(String, &'a RawValue)>);

impl<'de: 'a, 'a> Deserialize<'de> for Fields<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FieldsVisitor;
        impl<'de> Visitor<'de> for FieldsVisitor {
            type Value = Fields<'de>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut fields = Vec::new();
                while let Some(entry) = map.next_entry()? {
                    fields.push(entry);
                }
                Ok(Fields(fields))
            }
        }
        deserializer.deserialize_map(FieldsVisitor)
    }
}

mod scripted;
mod seen;

use scripted::{Changed, Made};
pub use seen::Seen;

#[cfg(test)]
mod tests;
