//! `knn` (ADR 0187): the documents whose vectors are nearest to one. Every vector is compared, so what is found are the
//! nearest there are, with nothing to build and nothing to keep in memory.
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/k-nn/index/>

use num_traits::AsPrimitive;
use tantivy::{DocAddress, query::BooleanQuery};

use super::{
    compile::{Compiled, Context},
    gathered::Gathering,
    nested::{self, Nesting},
    query::Query,
    uncreated,
};
use crate::{
    error::IndexError,
    fields,
    mapping::{FieldType, KnnField, SearchedBy, has_length},
    vector::{DataType, Space, read, sketch::Sketched, space::Probe},
};
use scan::Scan;

/// How many vectors are compared in full for each that is asked for, when a query does not say. On embeddings of short
/// texts, that finds more than 99 of 100 of the nearest.
const OVERSAMPLE: f32 = 10.0;

/// The least that are compared in full, as in OpenSearch.
const LEAST: usize = 100;

mod objects;
mod parse;
mod scan;
pub mod usage;

pub use objects::{Found, Near};
pub use parse::parse;

/// A parsed `knn` query.
#[derive(Debug, Clone, PartialEq)]
pub struct Knn {
    pub field: String,
    pub vector: Vec<f32>,
    pub limit: Limit,
    /// What a document must match to be compared.
    pub filter: Option<Box<Query>>,
    pub ignore_unmapped: bool,
    /// Whether a document of a `nested` query is scored by all its vectors, not by the nearest alone.
    pub expand_nested_docs: bool,
    /// How many vectors to compare in full for each that is asked for, of those whose sketches are near.
    pub oversample: Option<f32>,
    pub boost: f32,
}

impl Knn {
    /// How many vectors to compare in full, of those with the nearest sketches, to find the `k` nearest.
    fn candidates(&self, k: usize) -> usize {
        let k: f32 = k.as_();
        let candidates: usize = (k * self.oversample.unwrap_or(OVERSAMPLE)).ceil().as_();
        candidates.max(LEAST)
    }
}

/// How many documents a query finds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Limit {
    /// This many on each shard.
    Nearest(usize),
    /// Those not farther away.
    Distance(f32),
    /// Those not scored lower.
    Score(f32),
}

/// `query` on a shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a field without vectors and for a vector or a limit that does not fit it, and
/// those of its filter.
pub fn compile(ctx: &Context<'_>, query: &Knn) -> Result<Compiled, IndexError> {
    usage::NODE.query(query);
    let mut found = Gathering::new(ctx.searcher, "the nearest vectors");
    let path = query.field.as_str();
    let refused = |why: String| uncreated::refused(ctx, why);
    let field = match fields::lookup(ctx.mappings, path) {
        Some(FieldType::Knn(field)) => field,
        None if query.ignore_unmapped => return Ok(Box::new(found.finish()?)),
        _ => return Err(refused(format!("Field '{path}' is not knn_vector type."))),
    };
    if field.searched_by == SearchedBy::Scripts {
        return Err(refused(format!(
            "Field '{path}' is not built for ANN search."
        )));
    }
    field.ready().map_err(|err| refused(err.reason))?;
    let probe = probe(field, &query.vector).map_err(|err| refused(err.reason))?;
    let within = Within::new(field, query.limit).map_err(|err| refused(err.reason))?;
    let objects = nested::levels(ctx.mappings, "", path);
    if objects.is_empty() && query.expand_nested_docs {
        return Err(refused(
            "Invalid value provided for the [expand_nested_docs] field. [expand_nested_docs] is only supported with a nested \
             field."
                .to_owned(),
        ));
    }
    let most = match query.limit {
        Limit::Nearest(k) => Some(k),
        Limit::Distance(_) | Limit::Score(_) => None,
    };
    let candidates = most.map(|k| query.candidates(k));
    let sketched = field.is_sketched().then(|| Sketched::new(&probe));
    let scan = Scan {
        path,
        field,
        probe: &probe,
        within,
        most,
        first: sketched.as_ref().zip(candidates),
    };
    let nearest = match (ctx.nesting.scope(), objects.last()) {
        (None, None) => among(ctx, query, &scan)?,
        (None, Some(path)) if ctx.nesting.finds_candidates() => {
            let parents = objects::parents(ctx, query, &scan, path)?;
            parents.iter().map(|at| (*at, 0.0)).collect()
        }
        (Some(scope), Some(path)) if scope.path() == *path => {
            objects::nearest(ctx, query, &scan, scope)?
        }
        // The vectors are those of other documents.
        _ => Vec::new(),
    };
    for (at, distance) in nearest {
        found.add(at, field.space().score(distance) * query.boost);
    }
    Ok(Box::new(found.finish()?))
}

/// The distance of every document of `among` whose vector in `field` can be measured from `probe`, in order.
///
/// # Errors
///
/// Any tantivy failure.
pub fn distances(
    ctx: &Context<'_>,
    (path, field): (&str, &KnnField),
    probe: &Probe,
    among: &Compiled,
) -> Result<Vec<(DocAddress, f32)>, IndexError> {
    let scan = Scan {
        path,
        field,
        probe,
        within: Within::ANY,
        most: None,
        first: None,
    };
    scan.run(ctx.searcher, Some(among))
}

/// The documents that `scan` finds among those that the filter of `query` lets through and the user's role shows. Were the
/// nearest chosen among hidden ones too, their absence would tell where those are.
fn among(
    ctx: &Context<'_>,
    query: &Knn,
    scan: &Scan<'_>,
) -> Result<Vec<(DocAddress, f32)>, IndexError> {
    // Neither is told what is around the query, which comes after the nearest.
    let alone = Context {
        nesting: Nesting::default().unscored(),
        ..*ctx
    };
    let filters = query.filter.as_deref().into_iter().chain(ctx.role);
    let filters = filters.map(|filter| super::compile::compile(filter, &alone));
    let filters = filters.collect::<Result<Vec<_>, _>>()?;
    let all =
        (!filters.is_empty()).then(|| Box::new(BooleanQuery::intersection(filters)) as Compiled);
    scan.run(ctx.searcher, all.as_ref())
}

/// `vector` to measure the vectors of `field` from.
fn probe(field: &KnnField, vector: &[f32]) -> Result<Probe, IndexError> {
    let given = match field.data_type() {
        DataType::Binary => vector.len() * 8,
        _ => vector.len(),
    };
    if given != field.dimension() {
        return Err(IndexError::illegal_argument(format!(
            "Query vector has invalid dimension: {given}. Dimension should be: {}",
            field.dimension()
        )));
    }
    let checked = vector.iter().map(|number| match field.data_type() {
        // Nothing is near one that is not finite.
        DataType::Float => Ok(*number),
        data_type => read::check(data_type, *number),
    });
    let vector = checked.collect::<Result<Vec<f32>, _>>()?;
    if field.space() == Space::Cosine {
        has_length(&vector)?;
    }
    Ok(Probe::new(field.space(), vector))
}

/// The distances that a query takes.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Within {
    distance: f32,
    /// Whether it takes this distance itself.
    included: bool,
}

impl Within {
    /// Every distance that is a number.
    const ANY: Self = Self {
        distance: f32::INFINITY,
        included: false,
    };

    fn new(field: &KnnField, limit: Limit) -> Result<Self, IndexError> {
        let space = field.space();
        let refused = |what: &str| {
            Err(IndexError::illegal_argument(format!(
                "[knn] requires {what} for space type: {}",
                space.code_name()
            )))
        };
        if !matches!(limit, Limit::Nearest(_)) && field.data_type() == DataType::Binary {
            return Err(IndexError::illegal_argument(
                "Radial search is not supported for this configuration: engine=FAISS, data_type=BINARY, method=hnsw, \
                 compression=1x",
            ));
        }
        let distance = match limit {
            Limit::Nearest(_) => return Ok(Self::ANY),
            Limit::Distance(distance) if distance < 0.0 && space != Space::InnerProduct => {
                return refused("distance to be non-negative");
            }
            Limit::Score(score) if score > 1.0 && space != Space::InnerProduct => {
                return refused("score to be in the range [0, 1]");
            }
            // Lucene's distance is the product itself.
            Limit::Distance(product)
                if space == Space::InnerProduct && field.limits_are_within() =>
            {
                -product
            }
            Limit::Distance(distance) => distance,
            Limit::Score(score) => space.distance_of(score),
        };
        Ok(Self {
            distance,
            included: field.limits_are_within(),
        })
    }

    fn takes(self, distance: f32) -> bool {
        distance < self.distance || self.included && distance <= self.distance
    }
}

#[cfg(test)]
pub(super) mod tests;
