//! The measures of a ranking, and what each makes of the ratings of a query's hits.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/rank-eval/>

use num_traits::AsPrimitive;
use serde_json::{Value, json};

/// How a ranking is measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metric {
    pub kind: Kind,
    /// How many hits of each query count.
    pub k: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The share of relevant documents among the hits.
    Precision {
        threshold: i32,
        ignore_unlabeled: bool,
    },
    /// The share of the relevant documents that were found.
    Recall { threshold: i32 },
    /// One over the rank of the first relevant hit.
    ReciprocalRank { threshold: i32 },
    /// The gain of each hit, which counts less the lower it ranks.
    Dcg {
        normalize: bool,
        unknown: Option<i32>,
    },
    /// The chance that a reader who goes down the hits stops at each, over its rank.
    ExpectedReciprocalRank { maximum: i32, unknown: Option<i32> },
}

impl Metric {
    /// The score of a query and its details, from the rating of each hit (`None`: not rated) and those of all rated
    /// documents.
    pub fn score(&self, hits: &[Option<i32>], rated: &[i32]) -> (f64, Value) {
        let unrated = hits.iter().filter(|rating| rating.is_none()).count();
        match self.kind {
            Kind::Precision {
                threshold,
                ignore_unlabeled,
            } => {
                let found = relevant(hits.iter().flatten(), threshold);
                let counted = hits.len() - if ignore_unlabeled { unrated } else { 0 };
                let details = json!({"relevant_docs_retrieved": found, "docs_retrieved": counted});
                (share(found, counted), json!({ "precision": details }))
            }
            Kind::Recall { threshold } => {
                let found = relevant(hits.iter().flatten(), threshold);
                let all = relevant(rated.iter(), threshold);
                let details = json!({"relevant_docs_retrieved": found, "relevant_docs": all});
                (share(found, all), json!({ "recall": details }))
            }
            Kind::ReciprocalRank { threshold } => {
                let is_relevant =
                    |rating: &Option<i32>| rating.is_some_and(|rating| rating >= threshold);
                let first = hits.iter().position(is_relevant).map(|at| at + 1);
                let details =
                    json!({"first_relevant": first.map_or_else(|| json!(-1), |rank| json!(rank))});
                (
                    first.map_or(0.0, |rank| share(1, rank)),
                    json!({ "mean_reciprocal_rank": details }),
                )
            }
            Kind::Dcg { normalize, unknown } => {
                let ratings = hits.iter().map(|rating| rating.or(unknown));
                let dcg = gain(ratings);
                let mut details = json!({"dcg": dcg, "unrated_docs": unrated});
                let mut score = dcg;
                if normalize {
                    let mut best = rated.to_vec();
                    best.sort_unstable_by(|a, b| b.cmp(a));
                    let ideal = gain(best.into_iter().take(hits.len()).map(Some));
                    score = 0.0;
                    if ideal != 0.0 {
                        score = dcg / ideal;
                        details["ideal_dcg"] = ideal.into();
                        details["normalized_dcg"] = score.into();
                    }
                }
                (score, json!({ "dcg": details }))
            }
            Kind::ExpectedReciprocalRank { maximum, unknown } => {
                let (mut score, mut reads_on) = (0.0, 1.0);
                for (rank, rating) in ranked(hits.iter().map(|rating| rating.or(unknown))) {
                    let stops = (2_f64.powi(rating) - 1.0) / 2_f64.powi(maximum);
                    score += reads_on * stops / rank;
                    reads_on *= 1.0 - stops;
                }
                let details = json!({ "unrated_docs": unrated });
                (score, json!({ "expected_reciprocal_rank": details }))
            }
        }
    }
}

fn relevant<'a>(ratings: impl Iterator<Item = &'a i32>, threshold: i32) -> usize {
    ratings.filter(|rating| **rating >= threshold).count()
}

fn share(part: usize, whole: usize) -> f64 {
    let (part, whole): (f64, f64) = (part.as_(), whole.as_());
    if whole > 0.0 { part / whole } else { 0.0 }
}

/// Lucene's discounted cumulative gain of `ratings`, where a missing one gains nothing.
fn gain(ratings: impl Iterator<Item = Option<i32>>) -> f64 {
    ranked(ratings).fold(0.0, |gain, (rank, rating)| {
        gain + (2_f64.powi(rating) - 1.0) / ((rank + 1.0).ln() / 2_f64.ln())
    })
}

/// Each rating with its rank, which counts from 1.
fn ranked(ratings: impl Iterator<Item = Option<i32>>) -> impl Iterator<Item = (f64, i32)> {
    ratings.enumerate().filter_map(|(at, rating)| {
        let rank: f64 = (at + 1).as_();
        Some((rank, rating?))
    })
}

#[cfg(test)]
mod tests;
