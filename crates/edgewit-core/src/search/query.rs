//! The query DSL as parsed from the request body (spec §5 v1 queries), with OpenSearch's parse errors and positions.
//! What a query means for an index's fields is decided later, per shard (`compile`).
//! <https://docs.opensearch.org/3.10/query-dsl/>

use std::ops::Bound;

use serde_json::Value;

use crate::{
    aggs::zone::Zone,
    error::IndexError,
    json_tree::{Field, Kind, Node},
    ranges::Relation,
};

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
    /// A word of a `cross_fields` query.
    Blended(super::cross_fields::Blended),
    /// Words of which some share a place, such as synonyms, or phrases of them.
    Places(super::places::Places),
    /// A phrase whose parts may differ in length.
    Spans(super::spans::Spans),
    /// `prefix`, `wildcard` and `regexp`.
    TermPattern(super::term_pattern::TermPattern),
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
    ScriptScore(Box<super::script_score::ScriptScore>),
    /// `constant_score`: `filter`, every match scored `boost`.
    ConstantScore {
        filter: Box<Query>,
        boost: f32,
    },
    /// The query of a role: it reads every field, also those that the user may not see.
    AllFields(Box<Query>),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Range {
    pub field: String,
    pub gt: Option<Value>,
    pub gte: Option<Value>,
    pub lt: Option<Value>,
    pub lte: Option<Value>,
    pub format: Option<String>,
    /// Of the dates without an offset; UTC when not given.
    pub zone: Zone,
    /// How the ranges of a range field lie to it; other fields have none.
    pub relation: Relation,
    pub boost: f32,
}

impl Range {
    /// Whether it has no bound, so that any value is in it.
    #[must_use]
    pub fn is_unbounded(&self) -> bool {
        [&self.gt, &self.gte, &self.lt, &self.lte]
            .iter()
            .all(|bound| bound.is_none())
    }

    /// The bounds as texts, for a field that compares its values as such.
    #[must_use]
    pub fn texts(&self) -> (Bound<String>, Bound<String>) {
        let bound = |included: &Option<Value>, excluded: &Option<Value>| match (included, excluded)
        {
            (_, Some(value)) => Bound::Excluded(super::compile::text(value)),
            (Some(value), None) => Bound::Included(super::compile::text(value)),
            (None, None) => Bound::Unbounded,
        };
        (bound(&self.gte, &self.gt), bound(&self.lte, &self.lt))
    }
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
        return Err(IndexError::parsing(
            "[_na] query malformed, must start with start_object",
            node.pos,
        ));
    };
    let Some(first) = fields.first() else {
        return Err(IndexError::illegal_argument(format!(
            "query malformed, empty clause found at [{}:{}]",
            node.pos.line,
            node.pos.col + 1
        )));
    };
    if let Some(second) = fields.get(1) {
        return Err(IndexError::parsing(
            format!(
                "[{}] malformed query, expected [END_OBJECT] but found [FIELD_NAME]",
                first.name
            ),
            second.pos,
        ));
    }
    let query = clause(first)?;
    super::named::note(first, &query);
    Ok(query)
}

fn clause(clause: &Field) -> Result<Query, IndexError> {
    let body = &clause.value;
    match clause.name.as_str() {
        "match_all" => match_all(body),
        "match_none" => super::match_none::parse(body),
        "dis_max" => super::dis_max::parse(body),
        "boosting" => super::boosting::parse(body),
        "function_score" => super::function_score::parse(body),
        "term" => term(body),
        "terms" => terms(body),
        "terms_set" => super::covering::parse(body),
        "range" => range(body),
        "exists" => super::exists::parse(body),
        "ids" => ids(body),
        "bool" => bool_query::parse(body),
        "match" => super::full_text::match_query(body),
        "match_bool_prefix" => super::full_text::match_bool_prefix(body),
        "match_phrase" => super::full_text::match_phrase(body),
        "multi_match" => super::multi_match::parse(body),
        "prefix" => super::term_pattern::parse(super::term_pattern::Kind::Prefix, body),
        "wildcard" => super::term_pattern::parse(super::term_pattern::Kind::Wildcard, body),
        "fuzzy" => super::fuzzy::parse(body),
        "regexp" => super::term_pattern::parse(
            super::term_pattern::Kind::Regexp(super::lucene_regex::ALL),
            body,
        ),
        "query_string" => super::query_string::parse(body),
        "simple_query_string" => super::simple_query_string::parse(body),
        "match_phrase_prefix" => super::phrase_prefix::parse(body),
        "nested" => super::nested::parse(body),
        "knn" => super::knn::parse(body),
        "script_score" => super::script_score::parse(body),
        "constant_score" => super::constant_score::parse(body),
        "_geo_bucket" => super::geo_query::bucket(body),
        "geo_bounding_box" => super::geo_query::bounding_box(body),
        "geo_distance" => super::geo_query::distance(body),
        "geo_shape" => super::shape_query::parse(body),
        "geo_polygon" => super::shape_query::parse_polygon(body),
        name => Err(IndexError::parsing(
            format!("unknown query [{name}]"),
            body.pos,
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

pub(super) fn unsupported(query: &str, field: &Field) -> IndexError {
    IndexError::parsing(
        format!("[{query}] query does not support [{}]", field.name),
        field.value.pos,
    )
}

/// A `boost`: a number, or a string holding one.
///
/// # Errors
///
/// Java's `number_format_exception` for another value, and OpenSearch's `illegal_argument_exception` for one below 0.
pub(super) fn boost(query: &str, node: &Node) -> Result<f32, IndexError> {
    let number = match &node.kind {
        Kind::Number(number) => number.as_f64(),
        Kind::String(text) => text.trim().parse().ok(),
        _ => None,
    };
    let boost = number
        .map(to_f32)
        .ok_or_else(|| IndexError::number_format(&super::compile::text(&node.to_value())))
        .and_then(|boost| not_negative(query, boost));
    // These three are read by a parser that names the field.
    let names_field = matches!(query, "bool" | "ids" | "match_all");
    boost.map_err(|err| {
        if names_field {
            IndexError::x_content(node.pos, query, "failed to parse field [boost]", Some(err))
        } else {
            err
        }
    })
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
        kind => {
            let text = super::compile::text(&param.value.to_value());
            let number = match kind {
                Kind::Number(_) | Kind::String(_) => text.trim().parse().ok(),
                _ => None,
            };
            number.ok_or_else(|| IndexError::number_format(&text))
        }
    }
}

/// The one query of `node`: a query, or a list whose last one OpenSearch takes.
pub(super) fn one_of(node: &Node) -> Result<Option<Query>, IndexError> {
    match &node.kind {
        Kind::Array(items) => Ok(items
            .iter()
            .map(parse)
            .collect::<Result<Vec<_>, _>>()?
            .pop()),
        _ => parse(node).map(Some),
    }
}

/// The nearest `f32`, as Java's `floatValue` reads a boost.
fn to_f32(number: f64) -> f32 {
    number.to_string().parse().unwrap_or(f32::MAX)
}

fn match_all(body: &Node) -> Result<Query, IndexError> {
    let mut boost_value = 1.0;
    for field in object("match_all", body)? {
        match field.name.as_str() {
            "boost" => boost_value = boost("match_all", &field.value)?,
            "_name" => {}
            _ => return Err(unsupported("match_all", field)),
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
            second.pos,
        ));
    }
    Ok(field)
}

fn term(body: &Node) -> Result<Query, IndexError> {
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
            boost: boost_value,
        }));
    }
    Ok(Query::Term {
        field: field.name.clone(),
        value,
        boost: boost_value,
    })
}

fn terms(body: &Node) -> Result<Query, IndexError> {
    let mut boost_value = 1.0;
    let mut found = None;
    for field in object("terms", body)? {
        match (field.name.as_str(), &field.value.kind) {
            ("boost", _) => boost_value = boost("terms", &field.value)?,
            ("_name", _) => {}
            (_, Kind::Array(items)) => {
                if found.is_some() {
                    return Err(IndexError::parsing(
                        "[terms] query does not support multiple fields",
                        field.pos,
                    ));
                }
                found = Some((
                    field.name.clone(),
                    items.iter().map(Node::to_value).collect(),
                ));
            }
            _ => return Err(unsupported("terms", field)),
        }
    }
    let (field, values) = found.ok_or_else(|| {
        IndexError::parsing(
            "[terms] query requires a field with an array of values",
            body.pos,
        )
    })?;
    Ok(Query::Terms {
        field,
        values,
        boost: boost_value,
    })
}

fn range(body: &Node) -> Result<Query, IndexError> {
    let field = single_field("range", body)?;
    let params = object("range", &field.value)?;
    let mut range = Range {
        field: field.name.clone(),
        boost: 1.0,
        ..Range::default()
    };
    // The bounds that `from` and `to` give are in the range unless these say otherwise.
    let mut is_in = [true, true];
    for param in params {
        let value = || match &param.value.kind {
            Kind::Null => None,
            _ => Some(param.value.to_value()),
        };
        match param.name.as_str() {
            "gt" => range.gt = value(),
            "gte" | "from" => range.gte = value(),
            "lt" => range.lt = value(),
            "lte" | "to" => range.lte = value(),
            "format" => range.format = param.value.as_str().map(str::to_owned),
            "boost" => range.boost = boost("range", &param.value)?,
            "time_zone" => {
                let id = super::full_text::no_null("range", param)?;
                range.zone = Zone::of_query(&super::full_text::text(id))?;
            }
            "relation" => range.relation = relation(param)?,
            "include_lower" => is_in[0] = param.value.to_value() != false,
            "include_upper" => is_in[1] = param.value.to_value() != false,
            "_name" => {}
            _ => return Err(unsupported("range", param)),
        }
    }
    if !is_in[0] {
        range.gt = range.gt.or(range.gte.take());
    }
    if !is_in[1] {
        range.lt = range.lt.or(range.lte.take());
    }
    Ok(Query::Range(range))
}

/// How the ranges of a document should lie to that of the query.
fn relation(param: &Field) -> Result<Relation, IndexError> {
    let given = super::full_text::text(super::full_text::no_null("range", param)?);
    Ok(match given.to_lowercase().as_str() {
        "intersects" => Relation::Intersects,
        "within" => Relation::Within,
        "contains" => Relation::Contains,
        "disjoint" => {
            return Err(IndexError::illegal_argument(format!(
                "[range] query does not support relation [{given}]"
            )));
        }
        _ => {
            return Err(IndexError::illegal_argument(format!(
                "{given} is not a valid relation"
            )));
        }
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
                    .map(|item| match item.to_value() {
                        Value::String(text) => text,
                        other => other.to_string(),
                    })
                    .collect();
            }
            ("boost", _) => boost_value = boost("ids", &param.value)?,
            ("_name", _) => {}
            _ => return Err(unsupported("ids", param)),
        }
    }
    Ok(Query::Ids {
        values,
        boost: boost_value,
    })
}

mod bool_query;
#[cfg(test)]
mod tests;
