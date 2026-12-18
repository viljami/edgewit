//! A `_search` or `_count` request body and the URL's `from` and `size`, with OpenSearch's checks (spec §5).
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>

use serde_json::Value;

use super::{
    query::{self, Query},
    source::SourceFilter,
};
use crate::{
    aggs::{self, Agg},
    error::IndexError,
    json_tree::{self, Field, Kind, Node},
};

/// OpenSearch's `index.max_result_window` default.
pub const MAX_RESULT_WINDOW: u64 = 10_000;
/// `track_total_hits` when the request does not set it.
const DEFAULT_TRACK_TOTAL_HITS: u64 = 10_000;

#[derive(Debug, Clone, PartialEq)]
pub struct SearchRequest {
    pub query: Query,
    pub from: u64,
    pub size: u64,
    pub sort: Vec<SortSpec>,
    pub search_after: Option<Vec<Value>>,
    pub source: SourceFilter,
    /// `fields` and `docvalue_fields` (M11).
    pub fields: Vec<super::fetch_fields::FieldSpec>,
    pub docvalue_fields: Vec<super::fetch_fields::FieldSpec>,
    /// Count hits exactly up to this many; `None` leaves `hits.total` out.
    pub track_total_hits: Option<u64>,
    pub track_scores: bool,
    /// `aggs` or `aggregations`; the last one given counts.
    pub aggs: Option<Vec<Agg>>,
    /// `collapse` (T-153).
    pub collapse: Option<super::collapse::Collapse>,
    /// Alias filters by index (T-147); not part of the body.
    pub filters: super::Filters,
    /// `search_type=dfs_query_then_fetch` (ADR 0019): score text with the statistics of every shard searched.
    pub dfs: bool,
}

/// One `sort` entry as given: a field (or `_doc`, `_score`, `_index`), its order and where missing values go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortSpec {
    pub field: String,
    pub descending: bool,
    /// `missing: _first` (the default is `_last`).
    pub missing_first: bool,
}

impl Default for SearchRequest {
    fn default() -> Self {
        Self {
            query: Query::MatchAll { boost: 1.0 },
            from: 0,
            size: 10,
            sort: Vec::new(),
            search_after: None,
            source: SourceFilter::default(),
            fields: Vec::new(),
            docvalue_fields: Vec::new(),
            track_total_hits: Some(DEFAULT_TRACK_TOTAL_HITS),
            track_scores: false,
            aggs: None,
            collapse: None,
            filters: super::Filters::new(),
            dfs: false,
        }
    }
}

/// The request body as a positioned JSON tree; an empty body is `None`.
///
/// # Errors
///
/// `json_parse_exception` for a body that is not JSON (Edgewit's wording, ADR 0008).
pub fn body(body: &[u8]) -> Result<Option<Node>, IndexError> {
    let text = String::from_utf8_lossy(body);
    if text.trim().is_empty() {
        return Ok(None);
    }
    let node = json_tree::parse(&text).map_err(|err| {
        IndexError::of(
            crate::error::ErrorKind::JsonParseException,
            format!("failed to parse the request body: {err}"),
        )
    })?;
    if node.fields().is_none() {
        return Err(IndexError::parsing(
            format!("Unknown key for a {} in [null].", node.token()),
            node.pos,
        ));
    }
    Ok(Some(node))
}

/// Parses a `_search` body (`None`: no body) with the URL's `from` and `size`, which the body overrides.
///
/// # Errors
///
/// OpenSearch's `parsing_exception`, `x_content_parse_exception` and `illegal_argument_exception`.
pub fn search(
    body: Option<&Node>,
    from: Option<i64>,
    size: Option<i64>,
) -> Result<SearchRequest, IndexError> {
    let mut request = SearchRequest::default();
    let (mut from, mut size) = (from, size);
    for field in body.and_then(Node::fields).unwrap_or_default() {
        match field.name.as_str() {
            "query" => request.query = query::parse(&field.value)?,
            "from" => from = Some(integer(field)?),
            "size" => size = Some(integer(field)?),
            "sort" => request.sort = sort(&field.value)?,
            "search_after" => match &field.value.kind {
                Kind::Array(items) => {
                    request.search_after = Some(items.iter().map(Node::to_value).collect());
                }
                _ => return Err(unknown_key(field)),
            },
            "_source" => request.source = SourceFilter::parse(&field.value.to_value())?,
            "fields" => request.fields = super::fetch_fields::parse(field)?,
            "docvalue_fields" => request.docvalue_fields = super::fetch_fields::parse(field)?,
            "track_total_hits" => {
                request.track_total_hits = match &field.value.kind {
                    Kind::Bool(true) => Some(u64::MAX),
                    Kind::Bool(false) => None,
                    _ => Some(u64::try_from(integer(field)?).unwrap_or(0)),
                };
            }
            "track_scores" => request.track_scores = matches!(field.value.kind, Kind::Bool(true)),
            "aggs" | "aggregations" => {
                let parsed = aggs::parse(field)?;
                aggs::pipeline::check_parents(&parsed, None)?;
                request.aggs = Some(parsed);
            }
            "collapse" => request.collapse = Some(super::collapse::parse(field)?),
            "timeout" | "version" | "seq_no_primary_term" | "explain" => {}
            _ => return Err(unknown_key(field)),
        }
    }
    if let Some(from) = from {
        request.from = u64::try_from(from).map_err(|_| {
            IndexError::illegal_argument(format!(
                "[from] parameter cannot be negative, found [{from}]"
            ))
        })?;
    }
    if let Some(size) = size {
        request.size = u64::try_from(size).map_err(|_| {
            IndexError::illegal_argument(format!(
                "[size] parameter cannot be negative, found [{size}]"
            ))
        })?;
    }
    Ok(request)
}

/// Parses a `_count` body: only `query`.
///
/// # Errors
///
/// Those of a query, and `parsing_exception` for any other key.
pub fn count(body: Option<&Node>) -> Result<Query, IndexError> {
    let mut query = Query::MatchAll { boost: 1.0 };
    for field in body.and_then(Node::fields).unwrap_or_default() {
        match field.name.as_str() {
            "query" => query = query::parse(&field.value)?,
            name => {
                return Err(IndexError::parsing(
                    format!("request does not support [{name}]"),
                    field.pos,
                ));
            }
        }
    }
    Ok(query)
}

fn unknown_key(field: &Field) -> IndexError {
    IndexError::parsing(
        format!(
            "Unknown key for a {} in [{}].",
            field.value.token(),
            field.name
        ),
        field.value.pos,
    )
}

/// A whole number, or a string holding one.
fn integer(field: &Field) -> Result<i64, IndexError> {
    let number = match &field.value.kind {
        Kind::Number(number) => number.as_i64(),
        Kind::String(text) => text.parse().ok(),
        _ => None,
    };
    number.ok_or_else(|| unknown_key(field))
}

fn sort(node: &Node) -> Result<Vec<SortSpec>, IndexError> {
    match &node.kind {
        Kind::Array(items) => items.iter().map(sort_entry).collect(),
        _ => Ok(vec![sort_entry(node)?]),
    }
}

fn sort_entry(node: &Node) -> Result<SortSpec, IndexError> {
    let malformed = || {
        IndexError::parsing(
            "malformed sort format, expected a field name or an object",
            node.pos,
        )
    };
    if let Some(name) = node.as_str() {
        return Ok(SortSpec {
            descending: name == "_score",
            field: name.to_owned(),
            missing_first: false,
        });
    }
    let fields = node.fields().ok_or_else(malformed)?;
    let [field] = fields else {
        return Err(malformed());
    };
    let mut spec = SortSpec {
        field: field.name.clone(),
        descending: field.name == "_score",
        missing_first: false,
    };
    match &field.value.kind {
        Kind::String(order) => spec.descending = descending(order)?,
        Kind::Object(params) => {
            for param in params {
                match (param.name.as_str(), param.value.as_str()) {
                    ("order", Some(order)) => spec.descending = descending(order)?,
                    ("missing", Some(missing)) => spec.missing_first = missing == "_first",
                    ("mode" | "unmapped_type" | "format" | "numeric_type", _) => {}
                    _ => {
                        return Err(IndexError::parsing(
                            format!("[{}] unknown field [{}]", field.name, param.name),
                            param.pos,
                        ));
                    }
                }
            }
        }
        _ => return Err(malformed()),
    }
    Ok(spec)
}

fn descending(order: &str) -> Result<bool, IndexError> {
    match order.to_ascii_lowercase().as_str() {
        "asc" => Ok(false),
        "desc" => Ok(true),
        _ => Err(IndexError::illegal_argument(format!(
            "No enum constant org.opensearch.search.sort.SortOrder.{}",
            order.to_ascii_uppercase()
        ))),
    }
}

#[cfg(test)]
mod tests;
