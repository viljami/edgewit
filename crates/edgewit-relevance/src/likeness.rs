//! How alike the hits of two searches are. Every number has two decimals.

use std::collections::HashSet;

use serde_json::{Value, json};

use crate::{rounded, share};

/// The likeness of `one` and `other`, ids of documents without doubles, best first.
#[must_use]
pub fn of(one: &[String], other: &[String]) -> Vec<Value> {
    let all: HashSet<&String> = one.iter().chain(other).collect();
    let both = one.len() + other.len() - all.len();
    [
        ("jaccard", share(both, all.len())),
        ("rbo50", overlap(one, other, 0.5)),
        ("rbo90", overlap(one, other, 0.9)),
        ("frequencyWeighted", weighted(one, other)),
    ]
    .into_iter()
    .map(|(metric, value)| json!({"metric": metric, "value": rounded(value, 2)}))
    .collect()
}

/// The rank-biased overlap: what the lists share down to each depth, where the next depth counts `persistence` as much.
fn overlap(one: &[String], other: &[String], persistence: f64) -> f64 {
    let deepest = one.len().max(other.len());
    if deepest == 0 {
        return 0.0;
    }
    let (mut in_one, mut in_other) = (HashSet::new(), HashSet::new());
    let (mut shared, mut sum, mut weight) = (0, 0.0, 1.0);
    for depth in 0..deepest {
        if let Some(id) = one.get(depth) {
            in_one.insert(id);
            shared += usize::from(in_other.contains(id));
        }
        if let Some(id) = other.get(depth) {
            in_other.insert(id);
            shared += usize::from(in_one.contains(id));
        }
        sum += weight * share(shared, in_one.len().max(in_other.len()));
        weight *= persistence;
    }
    sum * (1.0 - persistence) / (1.0 - weight)
}

/// What the lists share when a document of a short list counts more.
fn weighted(one: &[String], other: &[String]) -> f64 {
    let known: HashSet<&String> = other.iter().collect();
    let both = one.iter().filter(|id| known.contains(id)).count();
    f64::midpoint(share(both, one.len()), share(both, other.len()))
}

#[cfg(test)]
mod tests;
