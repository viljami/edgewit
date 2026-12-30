//! The hits of a `hybrid`, once every shard has answered: their scores made comparable and joined, and what is left of them.

use std::{borrow::Cow, collections::HashMap};

use super::{Fusion, Hybrid, Parts, gathered::Legs, sorted};
use crate::{
    error::IndexError,
    search::{collect::Hit, request::SearchRequest, sort::Key},
};

/// How many hits a search has, and the score of the best.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    pub total: u64,
    pub max_score: Option<f32>,
}

/// The higher of the best scores of two shards; one without hits has none.
#[must_use]
pub fn higher(one: Option<f32>, other: Option<f32>) -> Option<f32> {
    match (one, other) {
        (Some(one), Some(other)) => Some(one.max(other)),
        (one, other) => one.or(other),
    }
}

/// Gives `hits`, those that `shards` answered to the `hybrid` of `request`, the scores that the search ranks them by;
/// those of another search stay as they are. Of a pipeline that explains them, it says what they are made of.
///
/// # Errors
///
/// OpenSearch's `search_phase_execution_exception` for a pipeline that is made for more or fewer queries, and for a page
/// after the last hit.
pub fn fuse(
    request: &SearchRequest,
    hits: &mut Vec<Hit>,
    shards: Vec<Legs>,
    found: Found,
) -> Result<(Found, Parts), IndexError> {
    let mut parts = Parts::default();
    let Some(hybrid) = &request.hybrid else {
        return Ok((found, parts));
    };
    if request.size == 0 && hybrid.depth.is_none() {
        let max_score = found.max_score.or(Some(0.0));
        return Ok((Found { max_score, ..found }, parts));
    }
    let any = !hits.is_empty();
    // Without hits there is nothing to make comparable, and no end to be after.
    if any {
        parts = score(hybrid, hits, shards).map_err(IndexError::in_query_phase)?;
    }
    let by_score = sorted::by_score(request);
    let least = request.narrow.min_score.filter(|_| by_score);
    let mut total = found.total;
    if let Some(least) = least {
        parts.at_least(least);
        hits.retain(|hit| hit.score >= least);
        total = hits.iter().map(|_| 1).sum();
    }
    let kept: u64 = hits.iter().map(|_| 1).sum();
    if any && request.from > kept {
        let why =
            "Reached end of search result, increase pagination_depth value to see more results";
        return Err(IndexError::illegal_argument(why).in_query_phase());
    }
    let most = hits.iter().fold(0.0, |most, hit| hit.score.max(most));
    let max_score = Some(most);
    Ok((Found { total, max_score }, parts))
}

fn score(hybrid: &Hybrid, hits: &mut [Hit], mut shards: Vec<Legs>) -> Result<Parts, IndexError> {
    let queries = hybrid.queries.len();
    // Without a pipeline that joins the scores, OpenSearch answers each query's raw hits between markers of its own.
    let mut fusion = hybrid
        .fusion
        .as_ref()
        .map_or_else(|| Cow::Owned(Fusion::default()), Cow::Borrowed);
    if let Some(weights) = &hybrid.weights {
        fusion.to_mut().combination.weights.clone_from(weights);
    }
    fusion.normalization.run(&mut shards, queries)?;
    fusion.combination.check(queries)?;
    let mut scores: HashMap<(usize, u64), Vec<f32>> = HashMap::new();
    for (target, legs) in shards.iter().enumerate() {
        for (query, leg) in legs.iter().enumerate() {
            for (global, score) in leg {
                let of = scores.entry((target, *global));
                let of = of.or_insert_with(|| vec![0.0; queries]);
                if let Some(place) = of.get_mut(query) {
                    *place = *score;
                }
            }
        }
    }
    for hit in hits {
        let of = scores.get(&(hit.target, hit.global));
        hit.score = of.map_or(0.0, |scores| fusion.combination.score(scores));
        for key in &mut hit.keys {
            if let Key::Score(score) = key {
                *score = hit.score;
            }
        }
    }
    Ok(Parts::of(&fusion, scores))
}
