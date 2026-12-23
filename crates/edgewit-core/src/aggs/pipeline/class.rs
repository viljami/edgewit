//! The Java classes OpenSearch names in the errors of aggregations.

use serde_json::Value;

use crate::{
    aggs::request::{Agg, AggKind, Metric},
    geo::cell::Grid,
};

/// The class that builds `kind`, below `org.opensearch.search.aggregations.`.
pub(super) fn builder(kind: &AggKind) -> &'static str {
    match kind {
        AggKind::Metric(Metric::Avg) => "metrics.AvgAggregationBuilder",
        AggKind::Metric(Metric::Min) => "metrics.MinAggregationBuilder",
        AggKind::Metric(Metric::Max) => "metrics.MaxAggregationBuilder",
        AggKind::Metric(Metric::Sum) => "metrics.SumAggregationBuilder",
        AggKind::Metric(Metric::Stats) => "metrics.StatsAggregationBuilder",
        AggKind::Metric(Metric::ExtendedStats) => "metrics.ExtendedStatsAggregationBuilder",
        AggKind::Metric(Metric::ValueCount) => "metrics.ValueCountAggregationBuilder",
        AggKind::Percentiles { is_ranks: true, .. } => "metrics.PercentileRanksAggregationBuilder",
        AggKind::Percentiles { .. } => "metrics.PercentilesAggregationBuilder",
        AggKind::MedianAbsoluteDeviation { .. } => {
            "metrics.MedianAbsoluteDeviationAggregationBuilder"
        }
        AggKind::WeightedAvg(_) => "metrics.WeightedAvgAggregationBuilder",
        AggKind::GeoBounds { .. } => "metrics.GeoBoundsAggregationBuilder",
        AggKind::GeoCentroid => "metrics.GeoCentroidAggregationBuilder",
        AggKind::Cardinality { .. } => "metrics.CardinalityAggregationBuilder",
        AggKind::TopHits(_) => "metrics.TopHitsAggregationBuilder",
        AggKind::Filter(_) => "bucket.filter.FilterAggregationBuilder",
        AggKind::Missing => "bucket.missing.MissingAggregationBuilder",
        AggKind::Global => "bucket.global.GlobalAggregationBuilder",
        AggKind::Nested(_) => "bucket.nested.NestedAggregationBuilder",
        AggKind::ReverseNested(_) => "bucket.nested.ReverseNestedAggregationBuilder",
        AggKind::Composite(_) => "bucket.composite.CompositeAggregationBuilder",
        _ => "AggregationBuilder",
    }
}

/// The Java factory OpenSearch names for a parent aggregation in its error.
pub(in crate::aggs) fn factory(kind: &AggKind) -> &'static str {
    match kind {
        AggKind::Terms { .. } => "TermsAggregatorFactory",
        AggKind::Histogram { .. } => "HistogramAggregatorFactory",
        AggKind::DateHistogram { .. } => "DateHistogramAggregatorFactory",
        AggKind::Range { dates: None, .. } => "RangeAggregatorFactory",
        AggKind::Range { .. } => "DateRangeAggregatorFactory",
        AggKind::IpRange(_) => "BinaryRangeAggregatorFactory",
        AggKind::GeoDistance(_) => "GeoDistanceRangeAggregatorFactory",
        AggKind::Grid(cells) if cells.grid == Grid::Geohash => "GeoHashGridAggregatorFactory",
        AggKind::Grid(_) => "GeoTileGridAggregatorFactory",
        AggKind::RareTerms(_) => "RareTermsAggregatorFactory",
        AggKind::Significant(_) => "SignificantTermsAggregatorFactory",
        AggKind::Sampler(sampler) if sampler.each.is_some() => "DiversifiedAggregatorFactory",
        AggKind::Sampler(_) => "SamplerAggregatorFactory",
        AggKind::AutoDates(_) => "AutoDateHistogramAggregatorFactory",
        AggKind::Varied(_) => "VariableWidthHistogramAggregatorFactory",
        AggKind::Adjacency(_) => "AdjacencyMatrixAggregatorFactory",
        AggKind::Filters(_) => "FiltersAggregatorFactory",
        AggKind::Composite(composite) if composite.multi.is_some() => {
            "MultiTermsAggregationFactory"
        }
        AggKind::Composite(_) => "CompositeAggregationFactory",
        AggKind::Missing => "MissingAggregatorFactory",
        AggKind::Global => "GlobalAggregatorFactory",
        _ => "AggregatorFactory",
    }
}

/// The class of `result`, the result of `agg`, which has buckets or hits.
pub(super) fn result(agg: &Agg, result: &Value) -> &'static str {
    match &agg.kind {
        AggKind::Terms { .. } => match first_key(result) {
            Some(Value::Number(key)) if key.is_f64() => "DoubleTerms",
            Some(Value::Number(_)) => "LongTerms",
            Some(_) => "StringTerms",
            None => "UnmappedTerms",
        },
        AggKind::RareTerms(_) => match first_key(result) {
            Some(Value::Number(_)) => "LongRareTerms",
            Some(_) => "StringRareTerms",
            None => "UnmappedRareTerms",
        },
        AggKind::Significant(_) => match first_key(result) {
            Some(Value::Number(_)) => "SignificantLongTerms",
            Some(_) => "SignificantStringTerms",
            None => "UnmappedSignificantTerms",
        },
        AggKind::Sampler(_) => "InternalSampler",
        AggKind::AutoDates(_) => "InternalAutoDateHistogram",
        AggKind::Varied(_) => "InternalVariableWidthHistogram",
        AggKind::IpRange(_) => "InternalBinaryRange",
        AggKind::GeoDistance(_) => "InternalGeoDistance",
        AggKind::Adjacency(_) => "InternalAdjacencyMatrix",
        AggKind::Grid(cells) if cells.grid == Grid::Geohash => "GeoHashGrid",
        AggKind::Grid(_) => "GeoTileGrid",
        AggKind::Histogram { .. } => "InternalHistogram",
        AggKind::DateHistogram { .. } => "InternalDateHistogram",
        AggKind::Range { dates: None, .. } => "InternalRange",
        AggKind::Range { .. } => "InternalDateRange",
        AggKind::Filters(_) => "InternalFilters",
        AggKind::Filter(_) => "InternalFilter",
        AggKind::Missing => "InternalMissing",
        AggKind::Global => "InternalGlobal",
        AggKind::Nested(_) => "InternalNested",
        AggKind::ReverseNested(_) => "InternalReverseNested",
        AggKind::Composite(composite) if composite.multi.is_some() => "InternalMultiTerms",
        AggKind::Composite(_) => "InternalComposite",
        AggKind::TopHits(_) => "InternalTopHits",
        AggKind::GeoBounds { .. } => "InternalGeoBounds",
        AggKind::GeoCentroid => "InternalGeoCentroid",
        _ => "InternalAggregation",
    }
}

fn first_key(result: &Value) -> Option<&Value> {
    result.get("buckets")?.get(0)?.get("key")
}
