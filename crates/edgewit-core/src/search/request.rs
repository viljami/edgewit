//! A `_search` or `_count` request body and the URL's `from` and `size`, with OpenSearch's checks (spec §5).
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>

use std::{sync::Arc, time::Duration};

use serde_json::Value;

use super::{
    annotate::Explain,
    hybrid::{self, Hybrid},
    named::NamedQueries,
    profile::Profile,
    query::Query,
    source::SourceFilter,
    validate,
};
use crate::{
    aggs::{self, Agg},
    error::IndexError,
    json_tree::{self, Field, Kind, Node},
    units,
};

/// `track_total_hits` when the request does not set it.
const DEFAULT_TRACK_TOTAL_HITS: u64 = 10_000;

mod sort;

pub use sort::{Among, Away, Missing, NumericType, SortMode, SortSpec, Validation, is_default};

#[derive(Debug, Clone, PartialEq)]
pub struct SearchRequest {
    pub query: Query,
    /// The `hybrid` that `query` is the union of.
    pub hybrid: Option<Box<Hybrid>>,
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
    /// With `dfs`, what every node of the cluster counted (ADR 0213); not part of the body.
    pub statistics: Option<Arc<super::statistics::Statistics>>,
    /// `version` and `seq_no_primary_term`.
    pub hit_meta: HitMeta,
    /// `post_filter`, `min_score`, `terminate_after` and `indices_boost`.
    pub narrow: super::narrow::Narrow,
    /// The queries with a `_name`, for `matched_queries`.
    pub named: NamedQueries,
    /// `explain` (ADR 0158).
    pub explain: Explain,
    /// `rescore` (ADR 0158).
    pub rescore: Vec<super::rescore::Rescore>,
    /// `suggest` (ADR 0164).
    pub suggest: Option<super::suggest::Suggest>,
    /// `profile`: say what each part of the search took.
    pub profile: Profile,
    /// `stats`: the groups that `_stats` counts the search in.
    pub stats: Arc<[String]>,
    /// `highlight`.
    pub highlight: Option<super::highlight::Highlight>,
    /// `slice`, for a scroll or point in time (ADR 0096).
    pub slice: Option<super::slice::Slice>,
    /// `timeout` (ADR 0115): [`Duration::MAX`] for `-1`, which has no limit whatever the node's default is; `None`
    /// when the request gives none.
    pub timeout: Option<Duration>,
    /// What its hits are a page of; not part of the body.
    pub paging: Paging,
    /// Refuse the search when a shard is missing or it runs out of time (`allow_partial_search_results=false`); not
    /// part of the body.
    pub whole: bool,
    /// `typed_keys`; not part of the body.
    pub names: super::typed_keys::Names,
    /// What a slow log says of it, when an index has one; not part of the body.
    pub asked: Option<Arc<crate::slow_log::searches::Asked>>,
}

/// What the hits of a search are a page of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paging {
    /// Itself, or a point in time.
    Search,
    Scroll,
}

/// The version fields each hit shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HitMeta {
    /// `version`: `_version`.
    pub version: bool,
    /// `seq_no_primary_term`: `_seq_no` and `_primary_term`.
    pub seq_no_primary_term: bool,
    /// `stored_fields: _none_`: neither `_id` nor `_source`.
    pub no_stored_fields: bool,
}

impl Default for SearchRequest {
    fn default() -> Self {
        Self {
            query: Query::MatchAll { boost: 1.0 },
            hybrid: None,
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
            statistics: None,
            hit_meta: HitMeta::default(),
            narrow: super::narrow::Narrow::default(),
            named: NamedQueries::default(),
            explain: Explain::No,
            rescore: Vec::new(),
            suggest: None,
            profile: Profile::No,
            stats: Arc::default(),
            highlight: None,
            slice: None,
            timeout: None,
            paging: Paging::Search,
            whole: false,
            names: super::typed_keys::Names::Plain,
            asked: None,
        }
    }
}

impl SearchRequest {
    /// Finds no hits when it only suggests: with no query (it is not `queried`) and no aggregations.
    fn only_suggests(&mut self, queried: bool) {
        if let Some(suggest) = &mut self.suggest
            && !queried
            && self.aggs.is_none()
        {
            suggest.alone = true;
            self.query = Query::MatchNone;
        }
    }

    /// Whether the answer has the best score, which OpenSearch looks for only when the best hits come first or
    /// `track_scores` asks for it.
    pub(super) fn shows_max_score(&self) -> bool {
        (self.size > 0 || self.hybrid.is_some())
            && (self.track_scores || sort::is_best_first(&self.sort))
    }

    /// `hits.total` of `total` hits, and whether it is exact.
    #[must_use]
    pub fn shown_total(&self, total: u64) -> Option<(u64, bool)> {
        self.track_total_hits
            .map(|limit| (total.min(limit), total <= limit))
    }
}

/// The request body as a positioned JSON tree; an empty body is `None`.
///
/// # Errors
///
/// `json_parse_exception` for a body that is not JSON (Edgewit's wording, ADR 0008).
pub fn body(body: &[u8]) -> Result<Option<Node>, IndexError> {
    read(body, json_tree::parse)
}

/// [`body`] from another node of the cluster, which has read it. Before 17.0 a node could give an object a name twice, for
/// the last to count.
///
/// # Errors
///
/// Those of [`body`].
pub fn body_from_node(body: &[u8]) -> Result<Option<Node>, IndexError> {
    read(body, json_tree::parse_repeated)
}

fn read(
    body: &[u8],
    parse: impl Fn(&str) -> Result<Node, String>,
) -> Result<Option<Node>, IndexError> {
    let text = String::from_utf8_lossy(body);
    if text.trim().is_empty() {
        return Ok(None);
    }
    let node = parse(&text).map_err(|err| not_json(&err))?;
    if node.fields().is_none() {
        return Err(IndexError::parsing(
            format!("Expected [START_OBJECT] but found [{}]", node.token()),
            node.pos,
        ));
    }
    Ok(Some(node))
}

/// The first JSON value of `text`, as a parser that OpenSearch reads one object with takes it; `None` when there is none.
///
/// # Errors
///
/// `json_parse_exception`.
pub fn first_value(text: &str) -> Result<Option<Node>, IndexError> {
    json_tree::parse_first(text).map_err(|err| not_json(&err))
}

fn not_json(error: &str) -> IndexError {
    let is_ours = !error.starts_with(crate::document::object::TWICE);
    let what = if is_ours {
        "failed to parse the request body: "
    } else {
        ""
    };
    IndexError::of(
        crate::error::ErrorKind::JsonParseException,
        format!("{what}{error}"),
    )
}

/// Refuses `script_fields`, unless it names none.
fn no_scripts(field: &Field) -> Result<(), IndexError> {
    match field.value.fields() {
        Some([]) => Ok(()),
        Some(_) => Err(IndexError::parsing(
            "[script_fields] is not supported: Edgewit runs no scripts",
            field.pos,
        )),
        None => Err(unknown_key(field)),
    }
}

/// The `query` of a search.
fn query_of(field: &Field) -> Result<(Query, Option<Box<Hybrid>>), IndexError> {
    if field.value.fields().is_none() {
        return Err(unknown_key(field));
    }
    hybrid::top(&field.value)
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
    let (mut source_given, mut stored_fields, mut queried) = (false, false, false);
    let mut source_stored = false;
    for field in body.and_then(Node::fields).unwrap_or_default() {
        match field.name.as_str() {
            "query" => {
                queried = true;
                (request.query, request.hybrid) = request.named.parsing(|| query_of(field))?;
            }
            "from" => from = Some(integer(field)?),
            "size" => size = Some(integer(field)?),
            "sort" => request.sort = sort::parse(field)?,
            "search_after" => match &field.value.kind {
                Kind::Array(items) => {
                    request.search_after = Some(items.iter().map(Node::to_value).collect());
                }
                _ => return Err(unknown_key(field)),
            },
            "_source" => {
                request.source = SourceFilter::parse(field)?;
                source_given = true;
            }
            "stored_fields" => {
                stored_fields = true;
                let names = names(field);
                request.hit_meta.no_stored_fields = no_stored_fields(&names)?;
                source_stored = names.iter().any(|name| name == "_source");
            }
            "script_fields" => no_scripts(field)?,
            "highlight" => request.highlight = Some(super::highlight::parse(field)?),
            "fields" => request.fields = super::fetch_fields::parse(field)?,
            "docvalue_fields" => request.docvalue_fields = super::fetch_fields::parse(field)?,
            "track_total_hits" => {
                request.track_total_hits = match &field.value.kind {
                    Kind::Bool(true) => Some(u64::MAX),
                    Kind::Bool(false) => None,
                    // Below zero, OpenSearch counts nothing.
                    _ => u64::try_from(integer(field)?).ok(),
                };
            }
            "track_scores" => request.track_scores = matches!(field.value.kind, Kind::Bool(true)),
            "aggs" | "aggregations" => {
                let mut parsed = aggs::parse(field)?;
                aggs::pipeline::arrange(&mut parsed)?;
                request.aggs = Some(aggs::composite::expand(parsed));
            }
            "collapse" => request.collapse = Some(super::collapse::parse(field)?),
            "rescore" => {
                request.rescore = request.named.parsing(|| super::rescore::parse(field))?;
            }
            "suggest" => request.suggest = Some(super::suggest::parse(field)?),
            "profile" => request.profile = Profile::parse(field)?,
            "slice" => request.slice = Some(super::slice::parse(field)?),
            "version" => request.hit_meta.version = matches!(field.value.kind, Kind::Bool(true)),
            "seq_no_primary_term" => {
                request.hit_meta.seq_no_primary_term = matches!(field.value.kind, Kind::Bool(true));
            }
            "stats" => request.stats = stats(field)?,
            "timeout" => request.timeout = Some(timeout(field)?),
            "explain" => request.explain = Explain::parse(field)?,
            "ext" => super::ext::check(field)?,
            "include_named_queries_score" => request.named.scored = flag(field)?,
            _ => {
                let narrow = &mut request.narrow;
                let read = request.named.parsing(|| super::narrow::read(narrow, field));
                if !read? {
                    return Err(unknown_key(field));
                }
            }
        }
    }
    request.only_suggests(queried);
    if source_stored {
        request.source.enabled = true;
    } else if stored_fields && !source_given || request.hit_meta.no_stored_fields {
        request.source.enabled = false;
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
/// Those of a query under a `parsing_exception`, and one for any other key.
pub fn count(body: Option<&Node>) -> Result<Query, IndexError> {
    let query = only_query("query", body)?;
    Ok(query.unwrap_or(Query::MatchAll { boost: 1.0 }))
}

/// Parses a body that has nothing but a query, called `key`.
///
/// # Errors
///
/// As [`count`].
pub fn only_query(key: &str, body: Option<&Node>) -> Result<Option<Query>, IndexError> {
    let mut query = None;
    for field in body.and_then(Node::fields).unwrap_or_default() {
        if field.name != key {
            let why = format!("request does not support [{}]", field.name);
            return Err(IndexError::parsing(why, field.pos));
        }
        query = Some(hybrid::top(&field.value).map_err(validate::of_body)?.0);
    }
    Ok(query)
}

/// The groups in `field`, a list of texts.
fn stats(field: &Field) -> Result<Arc<[String]>, IndexError> {
    let Kind::Array(items) = &field.value.kind else {
        return Err(unknown_key(field));
    };
    let name = |item: &Node| {
        if let Kind::String(name) = &item.kind {
            return Ok(name.clone());
        }
        let found = item.token();
        let reason = format!("Expected [VALUE_STRING] in [stats] but found [{found}]");
        Err(IndexError::parsing(reason, item.pos))
    };
    items.iter().map(name).collect()
}

/// The names in `field`, one or a list.
fn names(field: &Field) -> Vec<Value> {
    match field.value.to_value() {
        Value::Array(items) => items,
        one => vec![one],
    }
}

/// Whether `stored_fields` is `_none_`, alone.
fn no_stored_fields(names: &[Value]) -> Result<bool, IndexError> {
    let none = names.iter().any(|name| name == "_none_");
    if none && names.len() > 1 {
        return Err(IndexError::illegal_argument(
            "cannot combine _none_ with other fields",
        ));
    }
    Ok(none)
}

pub(super) fn unknown_key(field: &Field) -> IndexError {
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

/// `true` or `false`, or a text that says so.
pub(super) fn flag(field: &Field) -> Result<bool, IndexError> {
    match &field.value.kind {
        Kind::Bool(flag) => Ok(*flag),
        Kind::String(text) => match text.as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(IndexError::illegal_argument(format!(
                "Failed to parse value [{text}] as only [true] or [false] are allowed."
            ))),
        },
        _ => Err(unknown_key(field)),
    }
}

/// A time value, for which a number or boolean is read as its text.
fn timeout(field: &Field) -> Result<Duration, IndexError> {
    let text = match &field.value.kind {
        Kind::Null | Kind::Object(_) | Kind::Array(_) => return Err(unknown_key(field)),
        Kind::String(text) => text.clone(),
        _ => field.value.to_value().to_string(),
    };
    Ok(units::time_value(&field.name, &text)?.unwrap_or(Duration::MAX))
}

#[cfg(test)]
mod tests;
