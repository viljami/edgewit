//! `hybrid`: up to five queries, each with its own best hits, whose scores are made comparable and then joined
//! (ADR 0296). Every shard answers the best hits of each query ([`gathered`]); once all have, [`fused`] ranks them as the
//! search pipeline says.
//! <https://docs.opensearch.org/3.10/query-dsl/compound/hybrid/>

use super::{
    named, params,
    query::{self, Bool, Query, object, unsupported},
    refused::{Refused, Why},
    request::SearchRequest,
};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
};

pub mod combination;
pub mod fused;
pub mod fusion;
pub mod gathered;
pub mod normalization;
mod scored;
mod sorted;
pub mod weights;

pub use fusion::Fusion;

const NAME: &str = "hybrid";

/// How many queries one `hybrid` may have.
const MOST: usize = 5;

/// OpenSearch's error for a `hybrid` inside of another query.
const NOT_TOP: &str = "hybrid query must be a top level query and cannot be wrapped into other queries. To use scoring \
                       wrapper queries (function_score, script_score, etc.) with hybrid sub-queries, replace the hybrid \
                       clause with a bool query using should clauses containing the same sub-queries";

const NO_SCROLL: &str = "Scroll operation is not supported in hybrid query";

/// The `hybrid` query of a search.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Hybrid {
    pub queries: Vec<Query>,
    /// `pagination_depth`: how many hits each query keeps on a shard. The search's `size` without one.
    pub depth: Option<i32>,
    /// `weights`, which count before those of the pipeline.
    pub weights: Option<Vec<f32>>,
    /// What the search pipeline makes of the scores; not part of the query.
    pub fusion: Option<Fusion>,
}

impl Hybrid {
    /// What any of the queries finds: the hits that the search counts and aggregates.
    #[must_use]
    pub fn union(&self) -> Query {
        Query::DisMax {
            queries: self.queries.clone(),
            tie_breaker: 0.0,
            boost: 1.0,
        }
    }
}

/// The `query` of a search or a `_count`: what it matches, and its `hybrid` when it is one.
///
/// # Errors
///
/// Those of a query, and OpenSearch's `parsing_exception` for a `hybrid` that it refuses.
pub fn top(node: &Node) -> Result<(Query, Option<Box<Hybrid>>), IndexError> {
    let Some(clause) = clause(node) else {
        return Ok((query::parse(node)?, None));
    };
    let hybrid = parse(&clause.value)?;
    let union = hybrid.union();
    named::note(clause, &union);
    Ok((union, Some(Box::new(hybrid))))
}

/// The `hybrid` that `node` is, also as the only clause of a `bool` or a `dis_max`.
fn clause(node: &Node) -> Option<&Field> {
    let [clause] = node.fields()? else {
        return None;
    };
    let within = match clause.name.as_str() {
        NAME => return clause.value.fields().map(|_| clause),
        "bool" => ["must", "should"].as_slice(),
        "dis_max" => &["queries"],
        _ => return None,
    };
    let [param] = clause.value.fields()? else {
        return None;
    };
    let only = match &param.value.kind {
        Kind::Array(items) => items.first().filter(|_| items.len() == 1)?,
        _ => &param.value,
    };
    let known = within.contains(&param.name.as_str());
    known.then(|| self::clause(only)).flatten()
}

/// Gives the `hybrid` of `request`, if it has one, what its search pipeline makes of the scores.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for `weights` that no pipeline reads.
pub fn give(request: &mut SearchRequest, fusion: Option<&Fusion>) -> Result<(), IndexError> {
    let Some(hybrid) = &mut request.hybrid else {
        return Ok(());
    };
    if fusion.is_none() && hybrid.weights.is_some() {
        return Err(IndexError::illegal_argument(
            "[hybrid] query [weights] requires a normalization or score-ranker processor: the resolved search pipeline \
             (from ?search_pipeline= or index.search.default_pipeline) has none, so nothing would read the weights. \
             Attach one, or add [fusion] to fuse without a pipeline",
        ));
    }
    hybrid.fusion = fusion.cloned();
    Ok(())
}

/// Refuses a `hybrid` in a search that counts the words of all shards first.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub fn check(request: &SearchRequest) -> Result<(), IndexError> {
    if request.dfs && request.hybrid.is_some() {
        let why = "hybrid query does not support search_type [dfs_query_then_fetch]";
        return Err(IndexError::illegal_argument(why));
    }
    Ok(())
}

/// The query of `request`, whose every match is read page by page, as `_delete_by_query` does.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a `hybrid`, which has no more than its best hits.
pub fn scrolled(request: SearchRequest) -> Result<Query, IndexError> {
    match request.hybrid {
        Some(_) => Err(IndexError::illegal_argument(NO_SCROLL)),
        None => Ok(request.query),
    }
}

/// A `hybrid` in another query, where only its union could count: every shard refuses it.
///
/// # Errors
///
/// Those of a `hybrid`.
pub(super) fn wrapped(body: &Node) -> Result<Query, IndexError> {
    parse(body).map(|_| Refused::because(Why::Hybrid(NOT_TOP)))
}

fn parse(body: &Node) -> Result<Hybrid, IndexError> {
    let mut hybrid = Hybrid::default();
    let (mut filter, mut given) = (None, None);
    for param in object(NAME, body)? {
        match (param.name.as_str(), &param.value.kind) {
            ("queries", Kind::Array(_) | Kind::Object(_)) => queries(param, &mut hybrid.queries)?,
            ("filter", Kind::Object(_)) => filter = Some(query::parse(&param.value)?),
            ("filter", _) => {
                let why = format!("[{NAME}] query's [filter] field must be a query object");
                return Err(IndexError::parsing(why, param.value.pos));
            }
            ("weights", Kind::Array(items)) => given = Some((items, param.value.pos)),
            ("weights", Kind::Null) | ("_name", Kind::String(_)) => {}
            ("weights", _) => {
                let why = weights::mistaken(weights::NO_NUMBERS);
                return Err(IndexError::parsing(why, param.value.pos));
            }
            ("fusion", _) => return Err(fusion::inline(param)),
            ("boost", Kind::Number(_) | Kind::String(_)) => {
                let boost = query::float(NAME, param)?;
                if (boost - 1.0).abs() > 0.0 {
                    return Err(unsupported(NAME, param));
                }
            }
            ("pagination_depth", Kind::Number(_) | Kind::String(_)) => {
                hybrid.depth = Some(params::number(&param.value)?);
            }
            ("boost" | "_name" | "pagination_depth", Kind::Null | Kind::Bool(_)) => {
                return Err(unsupported(NAME, param));
            }
            _ => {
                let why = format!("Field is not supported by [{NAME}] query");
                return Err(IndexError::parsing(why, param.value.pos));
            }
        }
    }
    if hybrid.queries.is_empty() {
        let why = format!("[{NAME}] requires 'queries' field with at least one clause");
        return Err(IndexError::parsing(why, body.end));
    }
    if let Some((items, pos)) = given {
        let weights = weights::of_request(items, hybrid.queries.len());
        let weights = weights
            .map_err(|why| IndexError::parsing(why.reason.clone(), pos).with_caused_by(why))?;
        hybrid.weights = Some(weights);
    }
    if let Some(filter) = filter {
        for query in &mut hybrid.queries {
            narrow(query, filter.clone());
        }
    }
    Ok(hybrid)
}

/// Has `query` find what matches `filter` alone. The nearest vectors are the nearest of those.
fn narrow(query: &mut Query, filter: Query) {
    let both = |queries| Bool {
        filter: queries,
        boost: 1.0,
        ..Bool::default()
    };
    if let Query::Knn(knn) = query {
        let filters = knn.filter.take().map(|own| *own).into_iter();
        let filters = filters.chain([filter]).collect();
        knn.filter = Some(Box::new(Query::Bool(both(filters))));
        return;
    }
    *query = Query::Bool(Bool {
        must: vec![std::mem::replace(query, Query::MatchNone)],
        ..both(vec![filter])
    });
}

/// Adds the queries of `param` to `found`.
fn queries(param: &Field, found: &mut Vec<Query>) -> Result<(), IndexError> {
    let Kind::Array(items) = &param.value.kind else {
        found.push(inner(&param.value)?);
        return Ok(());
    };
    if items.is_empty() {
        return Err(query::malformed(param.value.end));
    }
    for item in items {
        if found.len() == MOST {
            let why = format!("Number of sub-queries exceeds maximum supported by [{NAME}] query");
            return Err(IndexError::parsing(why, item.pos));
        }
        if item.fields().is_none() {
            return Err(query::malformed(item.pos));
        }
        found.push(inner(item)?);
    }
    Ok(())
}

/// One query of a `hybrid`, which is no other `hybrid`.
fn inner(node: &Node) -> Result<Query, IndexError> {
    if clause(node).is_some() {
        let why = "hybrid query cannot be nested in another hybrid query";
        return Ok(Refused::because(Why::Hybrid(why)));
    }
    query::parse(node)
}
