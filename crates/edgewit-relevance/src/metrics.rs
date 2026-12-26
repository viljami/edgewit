//! How good the hits of a query are when its documents were judged. Every number has two decimals.

use num_traits::AsPrimitive as _;
use serde_json::{Value, json};

use crate::{judgments::Ratings, rounded, share};

/// The metrics of `hits`, the ids of the first `size` documents that a search found, best first.
#[must_use]
pub fn of(hits: &[String], ratings: &Ratings, size: usize) -> Vec<Value> {
    let least = threshold(ratings);
    let is_relevant = |rating: f64| rating >= least && rating > 0.0;
    let judged = hits.iter().filter(|id| ratings.contains_key(*id)).count();
    let relevant = ratings
        .values()
        .filter(|rating| is_relevant(**rating))
        .count();
    let top = &hits[..hits.len().min(size)];

    let mut found = 0;
    let mut precisions = 0.0;
    let mut first = 0.0;
    let mut gains = Vec::with_capacity(top.len());
    for (at, id) in top.iter().enumerate() {
        let rating = ratings.get(id).copied();
        gains.push(rating.unwrap_or_default());
        if rating.is_some_and(is_relevant) {
            found += 1;
            precisions += share(found, at + 1);
            if found == 1 {
                first = share(1, at + 1);
            }
        }
    }
    let average = if found > 0 {
        let relevant: f64 = relevant.as_();
        precisions / relevant
    } else {
        0.0
    };
    let mut ideal: Vec<f64> = ratings.values().copied().collect();
    ideal.sort_by(|a, b| b.total_cmp(a));
    ideal.truncate(size);
    let (gain, best) = (discounted(&gains), discounted(&ideal));
    let normal = if best > 0.0 { gain / best } else { 0.0 };

    [
        (format!("Coverage@{size}"), share(judged, hits.len())),
        (format!("Precision@{size}"), share(found, top.len())),
        (format!("Recall@{size}"), share(found, relevant)),
        (format!("MAP@{size}"), average),
        ("MRR".to_owned(), first),
        (format!("DCG@{size}"), gain),
        (format!("NDCG@{size}"), normal),
    ]
    .into_iter()
    .map(|(metric, value)| json!({"metric": metric, "value": rounded(value, 2)}))
    .collect()
}

/// The least rating of a document that is relevant: half of the best one, or more when a tenth of the documents have more.
fn threshold(ratings: &Ratings) -> f64 {
    let mut sorted: Vec<f64> = ratings.values().copied().collect();
    sorted.sort_by(f64::total_cmp);
    let Some(best) = sorted.last().copied().filter(|best| *best != 0.0) else {
        return 0.0;
    };
    let at = (sorted.len() * 9).div_ceil(10) - 1;
    (best / 2.0).max(sorted[at])
}

/// The gain of documents with these ratings, which counts less the later they come.
fn discounted(ratings: &[f64]) -> f64 {
    let gains = ratings.iter().enumerate().map(|(at, rating)| {
        let place: f64 = (at + 2).as_();
        (rating.exp2() - 1.0) / place.log2()
    });
    gains.sum()
}

#[cfg(test)]
mod tests;
