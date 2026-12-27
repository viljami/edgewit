//! Measuring search quality as OpenSearch's Search Relevance Workbench does it (ADR 0348): sets of queries ([`queries`]),
//! picked from what people searched ([`sample`]),
//! judgments of how relevant documents are to them ([`judgments`]), also from clicks ([`clicks`]) and from a language model
//! ([`prompt`], [`answer`], [`rated`]), the numbers that say how
//! good hits are ([`metrics`]) or how alike two lists of them ([`likeness`]), and what else experiments need: the variants
//! of a hybrid search ([`variants`]) and whether what they used is still the same ([`signature`]). It does not search or
//! keep anything.
//! <https://docs.opensearch.org/3.10/search-plugins/search-relevance/using-search-relevance-workbench/>

use num_traits::AsPrimitive as _;

pub mod answer;
pub mod clicks;
pub mod judgments;
pub mod likeness;
pub mod metrics;
pub mod prompt;
pub mod queries;
pub mod rated;
pub mod sample;
pub mod signature;
pub mod text;
pub mod variants;

/// `number` with `digits` decimals, halves up as Java does it.
fn rounded(number: f64, digits: i32) -> f64 {
    let factor = 10_f64.powi(digits);
    (number * factor + 0.5).floor() / factor
}

/// `part` of `whole`; 0 of nothing.
fn share(part: usize, whole: usize) -> f64 {
    let (part, whole): (f64, f64) = (part.as_(), whole.as_());
    if whole > 0.0 { part / whole } else { 0.0 }
}
