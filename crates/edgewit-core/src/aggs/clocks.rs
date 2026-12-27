//! What each aggregation of a search with `profile` took on a shard ([`crate::search::profile`]).

use serde_json::Value;

use super::{Agg, composite::chain_of, request::AggKind};
use crate::{
    fields,
    mapping::{FieldType, Mappings},
    search::profile::clocks::Clocks as Spent,
};

pub(super) const OPEN: usize = 0;
pub(super) const COLLECT: usize = 1;
const WORK: [&str; 2] = ["build_leaf_collector", "collect"];
/// What OpenSearch times too and Edgewit does not: making empty states and handing them over.
const NEVER: [&str; 4] = [
    "initialize",
    "post_collection",
    "build_aggregation",
    "reduce",
];

/// A clock for each aggregation, those inside it included.
#[derive(Debug)]
pub struct Clocks(Vec<Spent<2>>);

impl Clocks {
    #[must_use]
    pub fn of(aggs: &[Agg]) -> Self {
        Self(aggs.iter().map(|_| Spent::default()).collect())
    }

    pub(super) fn on(&self, agg: usize) -> &Spent<2> {
        &self.0[agg]
    }

    /// The nanoseconds of all of them.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.0.iter().map(Spent::total).sum()
    }

    /// Each of `aggs`, which these are the clocks of on a shard with `mappings`, as OpenSearch shows it.
    #[must_use]
    pub fn shown(&self, aggs: &[Agg], mappings: &Mappings) -> Vec<Value> {
        let asked = |agg: &&Agg| !matches!(agg.kind, AggKind::Pipeline(_)) && !agg.is_internal();
        let shown = aggs.iter().filter(asked).map(|agg| {
            // The chain beside a `composite` does its work.
            let chain = chain_of(&agg.name);
            let at = aggs.iter().position(|other| other.name == chain);
            let at = at.or_else(|| aggs.iter().position(|other| other.name == agg.name));
            let spent = &self.0[at.unwrap_or_default()];
            let name = (collector(agg, mappings), agg.name.as_str());
            Value::Object(spent.shown(name, WORK, &NEVER))
        });
        shown.collect()
    }
}

/// OpenSearch's name for what collects `agg`: the name of the type and `Aggregator`.
fn collector(agg: &Agg, mappings: &Mappings) -> &'static str {
    let path = agg.source.field.as_deref().unwrap_or_default();
    let is_ranges = matches!(
        fields::with_doc_values(mappings, path),
        Ok(Some(FieldType::Range(_)))
    );
    match agg.kind.name() {
        "histogram" if is_ranges => "RangeHistogramAggregator",
        "date_histogram" if is_ranges => "DateRangeHistogramAggregator",
        "avg" => "AvgAggregator",
        "min" => "MinAggregator",
        "max" => "MaxAggregator",
        "sum" => "SumAggregator",
        "stats" => "StatsAggregator",
        "extended_stats" => "ExtendedStatsAggregator",
        "value_count" => "ValueCountAggregator",
        "percentiles" => "TDigestPercentilesAggregator",
        "percentile_ranks" => "TDigestPercentileRanksAggregator",
        "median_absolute_deviation" => "MedianAbsoluteDeviationAggregator",
        "matrix_stats" => "MatrixStatsAggregator",
        "weighted_avg" => "WeightedAvgAggregator",
        "geo_bounds" => "GeoBoundsAggregator",
        "geo_centroid" => "GeoCentroidAggregator",
        "cardinality" => "CardinalityAggregator",
        "terms" | "significant_terms" => "TermsAggregator",
        "histogram" => "NumericHistogramAggregator",
        "date_histogram" => "DateHistogramAggregator",
        "range" | "date_range" | "geo_distance" => "RangeAggregator",
        "ip_range" => "BinaryRangeAggregator",
        "geohash_grid" => "GeoHashGridAggregator",
        "geotile_grid" => "GeoTileGridAggregator",
        "geohex_grid" => "GeoHexGridAggregator",
        "rare_terms" => "RareTermsAggregator",
        "significant_text" => "MapStringTermsAggregator",
        "sampler" => "SamplerAggregator",
        "diversified_sampler" => "DiversifiedOrdinalsSamplerAggregator",
        "auto_date_histogram" => "FromSingle",
        "variable_width_histogram" => "VariableWidthHistogramAggregator",
        "adjacency_matrix" => "AdjacencyMatrixAggregator",
        "multi_terms" => "MultiTermsAggregator",
        "composite" => "CompositeAggregator",
        "filter" => "FilterAggregator",
        "filters" => "FiltersAggregator",
        "missing" => "MissingAggregator",
        "global" => "GlobalAggregator",
        "nested" => "NestedAggregator",
        "reverse_nested" => "ReverseNestedAggregator",
        _ => "Aggregator",
    }
}
