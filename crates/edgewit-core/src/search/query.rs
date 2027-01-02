//! The query DSL as parsed from the request body (spec §5 v1 queries), with OpenSearch's parse errors and positions.
//! What a query means for an index's fields is decided later, per shard (`compile`).
//! <https://docs.opensearch.org/3.10/query-dsl/>

use serde_json::Value;

use crate::{
    aggs::render::java_double,
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node, Pos},
    suggest,
};

pub use range::Range;
use range::range;

use super::given;

#[derive(Debug, Clone, PartialEq)]
pub enum Query {
    MatchAll {
        boost: f32,
    },
    Term {
        field: String,
        value: Value,
        boost: f32,
    },
    Terms {
        field: String,
        values: Vec<Value>,
        boost: f32,
    },
    /// `terms` with a bitmap for its values.
    InBitmap(super::in_bitmap::InBitmap),
    TermsSet(super::covering::TermsSet),
    Range(Range),
    Exists {
        field: String,
        boost: f32,
    },
    Ids {
        values: Vec<String>,
        boost: f32,
    },
    Bool(Bool),
    /// The full-text queries (M8).
    Match(super::full_text::Match),
    MatchPhrase(super::full_text::MatchPhrase),
    MultiMatch(super::multi_match::MultiMatch),
    CombinedFields(super::combined_fields::CombinedFields),
    MoreLikeThis(Box<super::more_like_this::MoreLikeThis>),
    CommonTerms(Box<super::common_terms::CommonTerms>),
    /// A word of a `combined_fields` query.
    CombinedWord(super::combined_fields::Word),
    /// A word of a `cross_fields` query.
    Blended(super::cross_fields::Blended),
    /// Words of which some share a place, such as synonyms, or phrases of them.
    Places(super::places::Places),
    /// A phrase whose parts may differ in length.
    Spans(super::spans::Spans),
    /// `prefix`, `wildcard` and `regexp`.
    TermPattern(super::term_pattern::TermPattern),
    /// One whose `rewrite` is no method.
    Refused(super::refused::Refused),
    /// `fuzzy`, and the `term~2` of `query_string`.
    Fuzzy(super::fuzzy::Fuzzy),
    /// `query_string` and `q=` (M10), and `simple_query_string` in its terms.
    QueryString(super::query_string::QueryString),
    /// `match_phrase_prefix`.
    PhrasePrefix(super::phrase_prefix::PhrasePrefix),
    /// `geo_bounding_box` and `geo_distance` on a `geo_point` field.
    Geo {
        field: String,
        shape: crate::geo::Shape,
        /// An index without the field has no matches; it refuses the query otherwise.
        ignore_unmapped: bool,
        boost: f32,
    },
    /// `geo_shape` and `geo_polygon`.
    Shape(super::shape_query::ShapeQuery),
    /// Documents matching any of `queries`, scored by the best plus `tie_breaker` times the others: `dis_max`, or a
    /// pattern or a range of `query_string` on several fields.
    DisMax {
        queries: Vec<Query>,
        tie_breaker: f32,
        boost: f32,
    },
    MatchNone,
    Boosting(Box<super::boosting::Boosting>),
    FunctionScore(Box<super::function_score::FunctionScore>),
    Nested(super::nested::Nested),
    /// The documents with the nearest vectors.
    Knn(super::knn::Knn),
    /// Documents with a number to score by.
    RankFeature(super::rank_feature::RankFeature),
    /// Documents with some of the words that a query weighs.
    NeuralSparse(super::neural_sparse::NeuralSparse),
    DistanceFeature(super::distance_feature::DistanceFeature),
    /// Documents whose children or whose parent match a query.
    Related(super::related::Related),
    /// The children of one document.
    ParentId(super::related::ParentId),
    /// Documents that a script says yes to.
    Script(Box<super::script_query::ScriptQuery>),
    ScriptScore(Box<super::script_score::ScriptScore>),
    /// The queries of learning to rank.
    Ltr(Box<super::ltr::Ltr>),
    /// Documents whose saved query matches a document.
    Percolate(super::percolate::Percolate),
    Intervals(super::intervals::Intervals),
    /// The `span_*` queries.
    Span(super::span_query::SpanQuery),
    /// `constant_score`: `filter`, every match scored `boost`.
    ConstantScore {
        filter: Box<Query>,
        boost: f32,
    },
    /// Documents that show a text, which may be a mask.
    Showing(super::showing::Showing),
    /// The query of a role: it reads every field, also those that the user may not see.
    AllFields(Box<Query>),
    /// A clause on documents that names fields of their `nested` objects, which no document has.
    Outside(Box<Query>),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Bool {
    pub must: Vec<Query>,
    pub should: Vec<Query>,
    pub must_not: Vec<Query>,
    pub filter: Vec<Query>,
    /// As given: a count (`2`, `-1`) or a percentage (`"50%"`).
    pub minimum_should_match: Option<String>,
    pub boost: f32,
}

/// Parses a query object such as `{"term": {"k": "a"}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` (with the position), `x_content_parse_exception` for `bool`, or
/// `illegal_argument_exception`.
pub fn parse(node: &Node) -> Result<Query, IndexError> {
    let Some(fields) = node.fields() else {
        // OpenSearch looks one token further.
        return Err(malformed(one_further(node)));
    };
    let Some(first) = fields.first() else {
        return Err(shape::empty(node));
    };
    // Most of OpenSearch's queries check what they were given once they are read, and `neural_sparse` one token later.
    let end = match first.name.as_str() {
        super::neural_sparse::NAME => node.end,
        _ => first.value.end,
    };
    if let Some(error) = shape::misplaced(first) {
        return Err(error.read_until(end));
    }
    // Queries nest: each step here takes room on the stack for every one of them.
    let query = match clause(first) {
        Ok(query) => query,
        Err(error) => return Err(error.read_until(end)),
    };
    if let Some(error) = unnamed::refused(first) {
        return Err(error.read_until(end));
    }
    if let Some(second) = fields.get(1) {
        return Err(shape::more(first, second));
    }
    super::named::note(first, &query);
    Ok(query)
}

/// The query that `param` of a `query` is, which takes no text or number for one.
pub(super) fn inner(query: &str, param: &Field) -> Result<Query, IndexError> {
    match param.value.kind {
        Kind::Object(_) | Kind::Array(_) | Kind::Null => parse(&param.value),
        _ => Err(unsupported(query, param)),
    }
}

fn clause(clause: &Field) -> Result<Query, IndexError> {
    let body = &clause.value;
    if body.fields().is_none() {
        return object(&clause.name, body).map(|_| Query::MatchNone);
    }
    match clause.name.as_str() {
        "match_all" => match_all(body),
        "match_none" => super::match_none::parse(body),
        "dis_max" => super::dis_max::parse(body),
        "boosting" => super::boosting::parse(body),
        "hybrid" => super::hybrid::wrapped(body),
        "function_score" => super::function_score::parse(body),
        "term" => term(body),
        "terms" => super::terms_lookup::terms(body),
        "terms_set" => super::covering::parse(body),
        "range" => range(body),
        "exists" => super::exists::parse(body),
        "ids" => ids(body),
        "bool" => bool_query::parse(body),
        "match" => super::full_text::match_query(body),
        "match_bool_prefix" => super::full_text::match_bool_prefix(body),
        "match_phrase" => super::full_text::match_phrase(body),
        "multi_match" => super::multi_match::parse(body),
        "combined_fields" => super::combined_fields::parse(body),
        "common" => super::common_terms::parse(body),
        "more_like_this" => super::more_like_this::parse(body),
        "prefix" => super::term_pattern::parse(super::term_pattern::Kind::Prefix, body),
        "wildcard" => super::term_pattern::parse(super::term_pattern::Kind::Wildcard, body),
        "fuzzy" => super::fuzzy::parse(body),
        "regexp" => super::term_pattern::parse(
            super::term_pattern::Kind::Regexp(super::lucene_regex::Rules::default()),
            body,
        ),
        "query_string" => super::query_string::parse(body),
        "simple_query_string" => super::simple_query_string::parse(body),
        "match_phrase_prefix" => super::phrase_prefix::parse(body),
        "nested" => super::nested::parse(body),
        "knn" => super::knn::parse(body),
        super::neural::NAME => super::neural::parse(body),
        super::neural_sparse::NAME => super::neural_sparse::parse(body),
        "rank_feature" => super::rank_feature::parse(body),
        "distance_feature" => super::distance_feature::parse(body),
        "has_child" => super::related::has_child(body),
        "has_parent" => super::related::has_parent(body),
        "parent_id" => super::related::parent_id(body),
        super::script_query::NAME => super::script_query::parse(body),
        "script_score" => super::script_score::parse(body),
        name if super::ltr::NAMES.contains(&name) => super::ltr::parse(name, body),
        "percolate" => super::percolate::parse(body),
        "intervals" => super::intervals::parse(body),
        name @ ("span_term" | "span_multi" | "span_near" | "span_gap" | "span_or" | "span_not"
        | "span_first" | "span_containing" | "span_within" | "span_field_masking"
        | "field_masking_span") => super::span_query::parse(name, body),
        super::agentic::NAME => super::agentic::parse(body),
        "constant_score" => super::constant_score::parse(body),
        "wrapper" => super::wrapper::parse(body),
        super::template_query::NAME => super::template_query::parse(body),
        super::showing::NAME => super::showing::parse(body),
        "_geo_bucket" => super::geo_query::bucket(body),
        "geo_bounding_box" => super::geo_query::bounding_box(body),
        "geo_distance" => super::geo_query::distance(body),
        "geo_shape" => super::shape_query::parse(body),
        "xy_shape" => super::shape_query::parse_plane(body),
        "geo_polygon" => super::shape_query::parse_polygon(body),
        name => Err(suggest::unregistered(
            "unknown query",
            name,
            body.pos,
            &suggest::known::queries(),
        )),
    }
}

/// The fields of a query's body, which must be an object.
pub(super) fn object<'a>(query: &str, body: &'a Node) -> Result<&'a [Field], IndexError> {
    body.fields().ok_or_else(|| {
        IndexError::parsing(
            format!("[{query}] query malformed, no start_object after query name"),
            body.pos,
        )
    })
}

/// The error of a `query` with an object parser, which it wraps.
fn unknown_field(query: &str, field: &Field) -> IndexError {
    wrapped(suggest::unknown_field(query, field), &field.value)
}

/// The error of an object parser at `node`, as the queries give it that pass it on.
fn wrapped(cause: IndexError, node: &Node) -> IndexError {
    IndexError::parsing(cause.reason.clone(), node.pos).with_caused_by(cause)
}

pub(super) fn unsupported(query: &str, field: &Field) -> IndexError {
    unsupported_at(query, field, field.value.pos)
}

/// [`unsupported`] where OpenSearch has read on to `pos`.
pub(super) fn unsupported_at(query: &str, field: &Field, pos: Pos) -> IndexError {
    let why = format!("[{query}] query does not support [{}]", field.name);
    IndexError::parsing(why, pos)
}

/// A `boost`: a number, or a string holding one.
///
/// # Errors
///
/// Java's `number_format_exception` for another value, and OpenSearch's `illegal_argument_exception` for one below 0 and
/// `query_shard_exception` for one without an end.
pub(super) fn boost(query: &str, node: &Node) -> Result<f32, IndexError> {
    let boost = given::float(node).and_then(|boost| not_negative(query, boost));
    // These three are read by a parser that names the field.
    let boost = boost.map_err(|err| {
        let failed = |err| {
            IndexError::x_content(node.pos, query, "failed to parse field [boost]", Some(err))
        };
        match query {
            "bool" => failed(err),
            "ids" | "match_all" => wrapped(failed(err), node),
            _ => err,
        }
    })?;
    if boost.is_finite() {
        return Ok(boost);
    }
    let shown = java_double(boost.into());
    let why = format!("failed to create query: boost must be a positive float, got {shown}");
    Err(IndexError::of(ErrorKind::QueryShardException, why))
}

/// `boost`, unless it is below 0, or Java's `-0.0`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`, with the name of the query where OpenSearch writes the whole of it.
pub(super) fn not_negative(query: &str, boost: f32) -> Result<f32, IndexError> {
    if boost.is_sign_negative() {
        return Err(IndexError::illegal_argument(format!(
            "negative [boost] are not allowed in [{query}], use a value between 0 and 1 to deboost"
        )));
    }
    Ok(boost)
}

/// A number parameter as Java's `floatValue` reads it: a number, or a text holding one.
pub(super) fn float(query: &str, param: &Field) -> Result<f32, IndexError> {
    match &param.value.kind {
        Kind::Array(_) | Kind::Object(_) => Err(unsupported(query, param)),
        _ => given::float(&param.value),
    }
}

fn match_all(body: &Node) -> Result<Query, IndexError> {
    let mut boost_value = 1.0;
    for field in object("match_all", body)? {
        match field.name.as_str() {
            "boost" => boost_value = boost("match_all", &field.value)?,
            "_name" => {}
            _ => return Err(unknown_field("match_all", field)),
        }
    }
    Ok(Query::MatchAll { boost: boost_value })
}

/// A single-field query's field: exactly one, named.
pub(super) fn single_field<'a>(query: &str, body: &'a Node) -> Result<&'a Field, IndexError> {
    let fields = object(query, body)?;
    let Some(field) = fields.first() else {
        return Err(IndexError::illegal_argument("field name is null or empty"));
    };
    if let Some(second) = fields.get(1) {
        return Err(IndexError::parsing(
            format!(
                "[{query}] query doesn't support multiple fields, found [{}] and [{}]",
                field.name, second.name
            ),
            second.value.pos,
        ));
    }
    Ok(field)
}

/// OpenSearch's error for something at `pos` that is no query.
pub(super) fn malformed(pos: Pos) -> IndexError {
    IndexError::parsing("[_na] query malformed, must start with start_object", pos)
}

/// Whether OpenSearch finds nothing at `node`: it is `null` or an empty list.
pub(super) fn is_nothing(node: &Node) -> bool {
    match &node.kind {
        Kind::Array(items) => items.is_empty(),
        kind => *kind == Kind::Null,
    }
}

/// Where OpenSearch stands after it has read one token of the value at `node`.
pub(super) fn one_further(node: &Node) -> Pos {
    match &node.kind {
        Kind::Array(items) => items.first().map_or(node.end, |item| item.pos),
        _ => node.pos,
    }
}

/// Refuses a list in place of the value of the first field, for which OpenSearch then looks for another field.
///
/// # Errors
///
/// OpenSearch's `parsing_exception`.
pub(super) fn no_list(query: &str, body: &Node) -> Result<(), IndexError> {
    match body.fields().and_then(<[Field]>::first) {
        Some(field) if matches!(field.value.kind, Kind::Array(_)) => {
            let name = &field.name;
            let why = format!(
                "[{query}] query doesn't support multiple fields, found [{name}] and [null]"
            );
            Err(IndexError::parsing(why, one_further(&field.value)))
        }
        _ => Ok(()),
    }
}

fn term(body: &Node) -> Result<Query, IndexError> {
    if let Some(Field { value, .. }) = body.fields().and_then(<[Field]>::first)
        && let Kind::Array(_) = value.kind
    {
        let why = "[term] query does not support array of values";
        return Err(IndexError::parsing(why, value.pos));
    }
    let field = single_field("term", body)?;
    let (mut boost_value, mut case_insensitive) = (1.0, false);
    let value = match field.value.fields() {
        Some(params) => {
            let mut value = None;
            for param in params {
                match param.name.as_str() {
                    "value" => value = Some(param.value.to_value()),
                    "boost" => boost_value = boost("term", &param.value)?,
                    "case_insensitive" => {
                        case_insensitive = super::full_text::flag(&param.value)?;
                    }
                    "_name" => {}
                    _ => return Err(unsupported("term", param)),
                }
            }
            value.ok_or_else(|| IndexError::illegal_argument("value cannot be null"))?
        }
        None if field.value.kind == Kind::Null => {
            return Err(IndexError::illegal_argument("field name is null or empty"));
        }
        None => field.value.to_value(),
    };
    if value.is_null() {
        return Err(IndexError::illegal_argument("value cannot be null"));
    }
    if case_insensitive {
        return Ok(Query::TermPattern(super::term_pattern::TermPattern {
            kind: super::term_pattern::Kind::Term,
            field: field.name.clone(),
            value: super::compile::text(&value),
            case_insensitive,
            rewrite: None,
            boost: boost_value,
        }));
    }
    Ok(Query::Term {
        field: field.name.clone(),
        value,
        boost: boost_value,
    })
}

fn ids(body: &Node) -> Result<Query, IndexError> {
    let mut boost_value = 1.0;
    let mut values = Vec::new();
    for param in object("ids", body)? {
        match (param.name.as_str(), &param.value.kind) {
            ("values", Kind::Array(items)) => {
                values = items
                    .iter()
                    .map(|item| {
                        super::params::item(item).map_err(|why| {
                            let what = "failed to parse field [values]";
                            wrapped(
                                IndexError::x_content(item.pos, "ids", what, Some(why)),
                                item,
                            )
                        })
                    })
                    .collect::<Result<_, _>>()?;
            }
            ("values", Kind::String(id)) => values = vec![id.clone()],
            ("boost", _) => boost_value = boost("ids", &param.value)?,
            ("_name", _) => {}
            ("values", _) => {
                return Err(wrapped(super::params::refused("ids", param), &param.value));
            }
            _ => return Err(unknown_field("ids", param)),
        }
    }
    Ok(Query::Ids {
        values,
        boost: boost_value,
    })
}

mod bool_query;
mod range;
mod shape;
#[cfg(test)]
mod tests;
mod unnamed;
