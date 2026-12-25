//! The body of `_rank_eval`, read as OpenSearch reads it.

use std::collections::HashSet;

use serde_json::{Map, Value, json};

use super::{
    RankEval, Rated, Request, Search,
    build::{Read, Shape, at},
    metric::{Kind as Measure, Metric},
    template::{self, Source},
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node, Pos},
    search::{
        params,
        request::{self, first_value},
    },
};

const RANK_EVAL: Shape = Shape {
    name: "rank_eval",
    required: &["requests", "metric"],
    optional: &["templates"],
};
const REQUEST: Shape = Shape {
    name: "request",
    required: &["id", "ratings"],
    optional: &["request", "params", "template_id"],
};
const RATED_DOCUMENT: Shape = Shape {
    name: "rated_document",
    required: &["_index", "_id", "rating"],
    optional: &[],
};

const AMBIGUOUS: &str = "Ambiguous rated request: Set both, verbatim test request and test request template parameters.";

/// OpenSearch's defaults.
const K: i32 = 10;
const THRESHOLD: i32 = 1;
const MAX_CONCURRENT_SEARCHES: i32 = 10;

/// Reads the body of a `_rank_eval`.
pub fn parse(body: &str) -> Result<RankEval, IndexError> {
    let node = first_value(body)?
        .ok_or_else(|| IndexError::parse("request body or source parameter is required"))?;
    rank_eval(&node).map_err(|stopped| *stopped.error)
}

#[derive(Default)]
struct Parts {
    requests: Vec<Request>,
    metric: Option<Metric>,
    templates: Vec<(String, Source)>,
    max_concurrent_searches: Option<i32>,
}

fn rank_eval(node: &Node) -> Read<RankEval> {
    let read = |parts: &mut Parts, field: &Field| {
        match field.name.as_str() {
            "requests" => parts.requests = RANK_EVAL.each(field, request)?,
            "metric" => {
                if !matches!(field.value.kind, Kind::Object(_)) {
                    return Err(RANK_EVAL.refused(field));
                }
                let metric = metric(&field.value).map_err(|why| RANK_EVAL.failed(field, why))?;
                parts.metric = Some(metric);
            }
            "templates" => parts.templates = RANK_EVAL.each(field, template::parse)?,
            "max_concurrent_searches" => {
                parts.max_concurrent_searches = Some(RANK_EVAL.whole(field)?);
            }
            _ => return Err(RANK_EVAL.unknown(field)),
        }
        Ok(())
    };
    let make = |parts: &Parts| {
        if parts.requests.is_empty() {
            return Err(IndexError::illegal_argument(
                "Cannot evaluate ranking if no search requests with rated results are provided. Seen: []",
            ));
        }
        let untold = parts.requests.iter().find(|request| {
            parts.templates.is_empty() && matches!(request.search, Search::Template { .. })
        });
        untold.map_or(Ok(()), |request| {
            Err(IndexError::of(ErrorKind::IllegalStateException, format!(
                "Cannot evaluate ranking if neither template nor evaluation request is provided. Seen for request id: {}",
                request.id
            )))
        })
    };
    let (parts, ()) = RANK_EVAL.read(node, read, make)?;
    let metric = parts.metric.ok_or_else(|| {
        let why = IndexError::illegal_argument("Required [metric]");
        at(node.end, why)
    })?;
    Ok(RankEval {
        requests: parts.requests,
        metric,
        templates: parts.templates.into_iter().collect(),
        max_concurrent_searches: parts
            .max_concurrent_searches
            .unwrap_or(MAX_CONCURRENT_SEARCHES),
    })
}

#[derive(Default)]
struct RequestParts {
    id: String,
    ratings: Vec<Rated>,
    request: Option<Node>,
    params: Map<String, Value>,
    template_id: Option<String>,
    summary_fields: Vec<String>,
}

fn request(node: &Node) -> Read<Request> {
    let read = |parts: &mut RequestParts, field: &Field| {
        match field.name.as_str() {
            "id" => parts.id = REQUEST.text(field)?,
            "ratings" => parts.ratings = REQUEST.each(field, rated)?,
            "request" if matches!(field.value.kind, Kind::Object(_)) => {
                request::search(Some(&field.value), None, None).map_err(|error| {
                    let stood = stood(&error).unwrap_or(field.value.end);
                    REQUEST.failed(field, at(stood, error))
                })?;
                parts.request = Some(field.value.clone());
            }
            "params" if matches!(field.value.kind, Kind::Object(_)) => {
                if let Value::Object(params) = field.value.to_value() {
                    parts.params = params;
                }
            }
            "template_id" => parts.template_id = Some(REQUEST.text(field)?),
            "summary_fields" => parts.summary_fields = texts(field)?,
            "request" | "params" => return Err(REQUEST.refused(field)),
            _ => return Err(REQUEST.unknown(field)),
        }
        Ok(())
    };
    let (parts, search) = REQUEST.read(node, read, searched)?;
    Ok(Request {
        id: parts.id,
        ratings: parts.ratings,
        search,
        summary_fields: parts.summary_fields,
    })
}

/// The search of a request: its own, or one that a template makes.
fn searched(parts: &RequestParts) -> Result<Search, IndexError> {
    let search = match (&parts.request, &parts.template_id) {
        (Some(_), Some(_)) => Err(AMBIGUOUS),
        (Some(_), None) if !parts.params.is_empty() => Err(AMBIGUOUS),
        (Some(search), None) => Ok(Search::Body(search.clone())),
        (None, _) if parts.params.is_empty() => {
            Err("Need to set at least test request or test request template parameters.")
        }
        (None, None) => Err(
            "If template parameters are supplied need to set id of template to apply them to too.",
        ),
        (None, Some(id)) => Ok(Search::Template {
            id: id.clone(),
            params: parts.params.clone(),
        }),
    };
    let search = search.map_err(IndexError::illegal_argument)?;
    if let Search::Body(body) = &search {
        check(body)?;
    }
    let mut seen = HashSet::new();
    let twice = parts.ratings.iter().find(|rated| !seen.insert(&rated.key));
    twice.map_or(Ok(search), |Rated { key, .. }| {
        let key = [json!(key.0), json!(key.1)];
        Err(IndexError::illegal_argument(format!(
            "Found duplicate rated document key [{{\"_index\":{},\"_id\":{}}}] in evaluation request [{}]",
            key[0], key[1], parts.id
        )))
    })
}

/// Refuses the parts of a search that say nothing of its ranking.
///
/// # Errors
///
/// `illegal_argument_exception`.
pub fn check(search: &Node) -> Result<(), IndexError> {
    let asked = |names: &[&str]| {
        let fields = search.fields().unwrap_or_default().iter();
        fields
            .rev()
            .find(|field| names.contains(&field.name.as_str()))
    };
    let is_true = |name| asked(&[name]).is_some_and(|field| field.value.as_text() == "true");
    let why = if asked(&["suggest"]).is_some() {
        "contain a suggest section"
    } else if asked(&["aggs", "aggregations"]).is_some() {
        "contain aggregations"
    } else if asked(&["highlight"]).is_some() {
        "contain a highlighter section"
    } else if is_true("explain") {
        "use explain"
    } else if is_true("profile") {
        "use profile"
    } else {
        return Ok(());
    };
    Err(IndexError::illegal_argument(format!(
        "Query in rated requests should not {why}."
    )))
}

/// Where `error` says that it is, in its place or at the start of its reason.
fn stood(error: &IndexError) -> Option<Pos> {
    error.position().or_else(|| {
        let (place, _) = error.reason.strip_prefix('[')?.split_once(']')?;
        let (line, col) = place.split_once(':')?;
        Some(Pos {
            line: line.parse().ok()?,
            col: col.parse().ok()?,
        })
    })
}

/// A text, or a list of values as text.
fn texts(field: &Field) -> Read<Vec<String>> {
    match &field.value.kind {
        Kind::Array(nodes) => nodes
            .iter()
            .map(|node| params::text(node).map_err(|why| REQUEST.failed(field, at(node.pos, why))))
            .collect(),
        _ => Ok(vec![REQUEST.text(field)?]),
    }
}

#[derive(Default)]
struct RatedParts {
    index: String,
    id: String,
    rating: i32,
}

fn rated(node: &Node) -> Read<Rated> {
    let read = |parts: &mut RatedParts, field: &Field| {
        match field.name.as_str() {
            "_index" => parts.index = RATED_DOCUMENT.text(field)?,
            "_id" => parts.id = RATED_DOCUMENT.text(field)?,
            "rating" => parts.rating = RATED_DOCUMENT.whole(field)?,
            _ => return Err(RATED_DOCUMENT.unknown(field)),
        }
        Ok(())
    };
    let (parts, ()) = RATED_DOCUMENT.read(node, read, |_| Ok(()))?;
    Ok(Rated {
        key: (parts.index, parts.id),
        rating: parts.rating,
    })
}

/// The parameters of the metrics, which are read alike.
#[derive(Default)]
struct MetricParts {
    k: Option<i32>,
    threshold: Option<i32>,
    ignore_unlabeled: bool,
    normalize: bool,
    unknown: Option<i32>,
    maximum: i32,
}

fn metric(node: &Node) -> Read<Metric> {
    let unexpected = |pos: Pos, wanted: &str, found: &str| {
        let what = format!(
            "Failed to parse object: expecting token of type [{wanted}] but found [{found}]"
        );
        at(pos, IndexError::parsing(what, pos))
    };
    let fields = node.fields().unwrap_or_default();
    let Some(field) = fields.first() else {
        return Err(unexpected(node.end, "FIELD_NAME", "END_OBJECT"));
    };
    let shape = shape(&field.name).ok_or_else(|| {
        let Pos { line, col } = field.pos;
        let why = format!("[{line}:{col}] unknown field [{}]", field.name);
        at(
            field.pos,
            IndexError::of(ErrorKind::NamedObjectNotFoundException, why),
        )
    })?;
    let read = |parts: &mut MetricParts, param: &Field| {
        let name = param.name.as_str();
        if !shape.required.contains(&name) && !shape.optional.contains(&name) {
            return Err(shape.unknown(param));
        }
        match name {
            "k" => parts.k = Some(shape.whole(param)?),
            "relevant_rating_threshold" => parts.threshold = Some(shape.whole(param)?),
            "ignore_unlabeled" => parts.ignore_unlabeled = shape.flag(param)?,
            "normalize" => parts.normalize = shape.flag(param)?,
            "unknown_doc_rating" => parts.unknown = Some(shape.whole(param)?),
            _ => parts.maximum = shape.whole(param)?,
        }
        Ok(())
    };
    let (_, metric) = shape.read(&field.value, read, |parts| measured(&field.name, parts))?;
    match fields.get(1) {
        Some(more) => Err(unexpected(more.pos, "END_OBJECT", "FIELD_NAME")),
        None => Ok(metric),
    }
}

/// The parameters of the metric `name`; `None` when there is no such metric.
fn shape(name: &str) -> Option<Shape> {
    let (name, required, optional): (_, &[&str], &[&str]) = match name {
        "precision" => (
            "precision",
            &[],
            &["relevant_rating_threshold", "ignore_unlabeled", "k"],
        ),
        "recall" => ("recall", &[], &["relevant_rating_threshold", "k"]),
        "mean_reciprocal_rank" => ("reciprocal_rank", &[], &["relevant_rating_threshold", "k"]),
        "dcg" => ("dcg", &[], &["normalize", "unknown_doc_rating", "k"]),
        // OpenSearch calls its reader so.
        "expected_reciprocal_rank" => ("dcg", &["maximum_relevance"], &["unknown_doc_rating", "k"]),
        _ => return None,
    };
    Some(Shape {
        name,
        required,
        optional,
    })
}

/// The metric `name` with the parameters `parts`.
fn measured(name: &str, parts: &MetricParts) -> Result<Metric, IndexError> {
    let threshold = parts.threshold.unwrap_or(THRESHOLD);
    let k = parts.k.unwrap_or(K);
    let unknown = parts.unknown;
    let kind = match name {
        "precision" => Measure::Precision {
            threshold,
            ignore_unlabeled: parts.ignore_unlabeled,
        },
        "recall" => Measure::Recall { threshold },
        "mean_reciprocal_rank" => Measure::ReciprocalRank { threshold },
        "dcg" => Measure::Dcg {
            normalize: parts.normalize,
            unknown,
        },
        _ => Measure::ExpectedReciprocalRank {
            maximum: parts.maximum,
            unknown,
        },
    };
    if matches!(
        kind,
        Measure::Dcg { .. } | Measure::ExpectedReciprocalRank { .. }
    ) {
        return Ok(Metric { kind, k });
    }
    if threshold < 0 {
        return Err(IndexError::illegal_argument(
            "Relevant rating threshold for precision must be positive integer.",
        ));
    }
    if k <= 0 {
        return Err(IndexError::illegal_argument(
            "Window size k must be positive.",
        ));
    }
    Ok(Metric { kind, k })
}

#[cfg(test)]
mod tests;
