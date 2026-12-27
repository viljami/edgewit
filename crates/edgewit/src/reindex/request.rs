//! The body and parameters of `_reindex`.

use edgewit_core::{
    bulk,
    error::{ErrorKind, IndexError},
    if_version::IfVersion,
    json_tree::{self, Node},
    reindex::{Request, Routing},
    search, suggest,
};
use serde_json::{Map, Value};

use super::remote::{self, Remote};
use crate::{error::OpenSearchError, params};

/// Where the documents come from.
pub(super) enum Copy {
    /// Indices of this cluster.
    Local(Box<Request>),
    /// Another cluster (ADR 0136).
    Remote(Box<remote::Request>),
}

/// The request from the URL parameters and the body.
pub(super) fn parse(query: &[(String, String)], body: &[u8]) -> Result<Copy, OpenSearchError> {
    let text = body;
    let body: Map<String, Value> = match serde_json::from_slice(body) {
        Ok(Value::Object(body)) => body,
        _ => return Err(IndexError::parse("request body is required").into()),
    };
    let mut proceed = false;
    let mut max_docs = params::last(query, "max_docs")
        .map(str::to_owned)
        .map(Value::String);
    let (mut source, mut dest) = (None, None);
    for (name, value) in &body {
        match name.as_str() {
            "source" => source = value.as_object(),
            "dest" => dest = value.as_object(),
            "max_docs" | "size" => max_docs = Some(value.clone()),
            "conflicts" => proceed = conflicts(value)?,
            "script" => return Err(no_scripts()),
            other => return Err(unknown_part(text, other)),
        }
    }
    let mut errors = Vec::new();
    let source = source.cloned().unwrap_or_default();
    let dest = dest.cloned().unwrap_or_default();
    let remote = source.get("remote").map(remote).transpose()?;
    let indices = match &source.get("index") {
        Some(Value::String(index)) => vec![index.clone()],
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    };
    if indices.is_empty() {
        errors.push("use _all if you really want to copy from all existing indexes".to_owned());
    }
    let dest_index = dest
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if dest_index.is_empty() {
        errors.push("index must be specified".to_owned());
    } else if remote.is_none() && indices.contains(&dest_index) {
        errors.push(format!(
            "reindex cannot write into an index its reading from [{dest_index}]"
        ));
    }
    if remote.is_some() {
        errors.extend(more_slices(query)?);
    }
    if source.get("size").and_then(Value::as_u64) == Some(0) && remote.is_some() {
        errors.push("[size] cannot be [0] in a scroll context".to_owned());
    }
    if !errors.is_empty() {
        return Err(validation(&errors));
    }
    let (search_body, size) = source_parts(&source, remote.is_some())?;
    let Dest {
        create,
        pipeline,
        routing,
        versions,
    } = dest_parts(&dest)?;
    let max_docs = at_least_one(max_docs)?;
    if let Some(remote) = remote {
        params::time_value(query, "scroll")?;
        return Ok(Copy::Remote(Box::new(remote::Request {
            remote,
            indices,
            search: search_body,
            scroll: params::last(query, "scroll").unwrap_or("5m").to_owned(),
            size: max_docs.map_or(size, |max| {
                size.min(usize::try_from(max).unwrap_or(usize::MAX))
            }),
            max_docs,
            proceed,
            dest: dest_index,
            create,
            pipeline,
            routing,
            versions,
        })));
    }
    let node = search::request::body(Value::Object(search_body).to_string().as_bytes())
        .map_err(OpenSearchError::from)?;
    let parsed = search::request::search(node.as_ref(), None, None)?;
    Ok(Copy::Local(Box::new(Request {
        source: indices.join(","),
        query: search::hybrid::scrolled(parsed)?,
        size,
        max_docs,
        proceed,
        dest: dest_index,
        create,
        pipeline,
        routing,
        versions,
        whole: false,
    })))
}

/// `max_docs`, a number from 1 on.
fn at_least_one(max_docs: Option<Value>) -> Result<Option<u64>, OpenSearchError> {
    let Some(max) = max_docs.map(|value| number(&value)).transpose()? else {
        return Ok(None);
    };
    match u64::try_from(max) {
        Ok(max) if max > 0 => Ok(Some(max)),
        _ => Err(OpenSearchError::illegal_argument(
            "[max_docs] should be >= [slices]",
        )),
    }
}

/// `source.remote`, whose errors OpenSearch reports as those of `source`.
fn remote(value: &Value) -> Result<Remote, OpenSearchError> {
    Remote::parse(value).map_err(|cause| {
        IndexError::of(
            ErrorKind::XContentParseException,
            "[reindex] failed to parse field [source]",
        )
        .with_caused_by(cause)
        .into()
    })
}

/// What OpenSearch says about `slices`: a remote is read by one scroll.
fn more_slices(query: &[(String, String)]) -> Result<Option<String>, OpenSearchError> {
    let slices = match params::last(query, "slices") {
        None | Some("1") => return Ok(None),
        Some("auto") => 0,
        Some(other) => other.parse::<u32>().map_err(|_| {
            OpenSearchError::illegal_argument(format!(
                "Failed to parse int parameter [slices] with value [{other}]"
            ))
        })?,
    };
    Ok(Some(format!(
        "reindex from remote sources doesn't support slices > 1 but was [{slices}]"
    )))
}

/// How `dest` writes the copies.
struct Dest {
    /// `op_type: create`.
    create: bool,
    pipeline: Option<String>,
    routing: Routing,
    /// `version_type`.
    versions: IfVersion,
}

/// `dest.op_type`, `dest.pipeline`, `dest.routing` and `dest.version_type`.
fn dest_parts(dest: &Map<String, Value>) -> Result<Dest, OpenSearchError> {
    let create = match dest.get("op_type").and_then(Value::as_str) {
        None | Some("index") => false,
        Some("create") => true,
        Some(other) => {
            return Err(OpenSearchError::illegal_argument(format!(
                "op_type must be [index] or [create] but was [{other}]"
            )));
        }
    };
    let pipeline = dest
        .get("pipeline")
        .filter(|pipeline| !pipeline.is_null())
        .map(|pipeline| dest_text("pipeline", pipeline))
        .transpose()?;
    let routing = dest
        .get("routing")
        .map(|routing| dest_text("routing", routing))
        .transpose()?;
    let routing = dest_routing(routing.unwrap_or_default())?;
    if let Some(other) = dest.keys().find(|key| {
        !matches!(
            key.as_str(),
            "index" | "op_type" | "pipeline" | "routing" | "version_type"
        )
    }) {
        return Err(unknown(&format!("dest.{other}")));
    }
    let mut versions = IfVersion::default();
    if let Some(kind) = dest.get("version_type") {
        versions.set_type(dest_text("version_type", kind)?)?;
    }
    if create && versions.is_external() {
        let why = "create operations only support internal versioning. use index instead";
        return Err(IndexError::validation(why).into());
    }
    Ok(Dest {
        create,
        pipeline: pipeline.map(str::to_owned),
        routing,
        versions,
    })
}

/// The string `value` of the field `name` of `dest`.
fn dest_text<'a>(name: &str, value: &'a Value) -> Result<&'a str, OpenSearchError> {
    value.as_str().ok_or_else(|| {
        let token = bulk::token(value);
        let cause = IndexError::of(
            ErrorKind::XContentParseException,
            format!("[dest] {name} doesn't support values of type: {token}"),
        );
        IndexError::of(
            ErrorKind::XContentParseException,
            "[reindex] failed to parse field [dest]",
        )
        .with_caused_by(cause)
        .into()
    })
}

/// What `dest.routing` asks for: an empty new value is no routing.
fn dest_routing(text: &str) -> Result<Routing, OpenSearchError> {
    Ok(match (text, text.strip_prefix('=')) {
        ("" | "keep", _) => Routing::Keep,
        ("discard", _) | (_, Some("")) => Routing::Discard,
        (_, Some(value)) => Routing::Set(value.to_owned()),
        _ => {
            return Err(validation(&[
                "routing must be unset, [keep], [discard] or [=<some new value>]".to_owned(),
            ]));
        }
    })
}

/// The search body (`query`, and `_source` for a remote) and the batch size of `source`.
fn source_parts(
    source: &Map<String, Value>,
    remote: bool,
) -> Result<(Map<String, Value>, usize), OpenSearchError> {
    let mut search_body = Map::new();
    let mut size = edgewit_core::delete_by_query::BATCH_SIZE;
    for (name, value) in source {
        match name.as_str() {
            "index" | "remote" => {}
            "query" => {
                search_body.insert(name.clone(), value.clone());
            }
            "_source" if remote => {
                search_body.insert(name.clone(), value.clone());
            }
            "size" => {
                size = value
                    .as_u64()
                    .and_then(|size| usize::try_from(size).ok())
                    .unwrap_or(size);
            }
            other => return Err(unknown(&format!("source.{other}"))),
        }
    }
    Ok((search_body, size))
}

fn conflicts(value: &Value) -> Result<bool, OpenSearchError> {
    match value.as_str() {
        Some("abort") => Ok(false),
        Some("proceed") => Ok(true),
        _ => Err(OpenSearchError::illegal_argument(format!(
            "conflicts may only be \"proceed\" or \"abort\" but was [{}]",
            value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned)
        ))),
    }
}

fn number(value: &Value) -> Result<i64, OpenSearchError> {
    match value {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
    .ok_or_else(|| {
        OpenSearchError::illegal_argument(format!(
            "Failed to parse int parameter [max_docs] with value [{value}]"
        ))
    })
}

fn no_scripts() -> OpenSearchError {
    OpenSearchError::illegal_argument(
        "[script] is not supported by Edgewit: there is no scripting language",
    )
}

/// OpenSearch's error for the part `name` of the request `body`.
fn unknown_part(body: &[u8], name: &str) -> OpenSearchError {
    let tree = str::from_utf8(body)
        .ok()
        .and_then(|text| json_tree::parse(text).ok());
    let mut fields = tree.as_ref().and_then(Node::fields).into_iter().flatten();
    let field = fields.find(|field| field.name == name);
    field.map_or_else(
        || unknown(name),
        |field| suggest::unknown_field("reindex", field).into(),
    )
}

fn unknown(name: &str) -> OpenSearchError {
    IndexError::parse(format!("[reindex] unknown field [{name}]")).into()
}

fn validation(errors: &[String]) -> OpenSearchError {
    let listed = errors
        .iter()
        .enumerate()
        .map(|(n, error)| format!("{}: {error};", n + 1))
        .collect::<Vec<_>>()
        .concat();
    IndexError::of(
        ErrorKind::ActionRequestValidationException,
        format!("Validation Failed: {listed}"),
    )
    .into()
}
