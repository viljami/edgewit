//! The Java classes OpenSearch names in the errors of aggregations.

use serde_json::Value;

use crate::{
    aggs::request::{Agg, AggKind, Metric},
    geo::cell::Grid,
};

/// The class that builds `kind`, below `org.opensearch.`.
pub(super) fn builder(kind: &AggKind) -> &'static str {
    match kind {
        AggKind::Metric(Metric::Avg) => "search.aggregations.metrics.AvgAggregationBuilder",
        AggKind::Metric(Metric::Min) => "search.aggregations.metrics.MinAggregationBuilder",
        AggKind::Metric(Metric::Max) => "search.aggregations.metrics.MaxAggregationBuilder",
        AggKind::Metric(Metric::Sum) => "search.aggregations.metrics.SumAggregationBuilder",
        AggKind::Metric(Metric::Stats) => "search.aggregations.metrics.StatsAggregationBuilder",
        AggKind::Metric(Metric::ExtendedStats) => {
            "search.aggregations.metrics.ExtendedStatsAggregationBuilder"
        }
        AggKind::Metric(Metric::ValueCount) => {
            "search.aggregations.metrics.ValueCountAggregationBuilder"
        }
        AggKind::Percentiles { is_ranks: true, .. } => {
            "search.aggregations.metrics.PercentileRanksAggregationBuilder"
        }
        AggKind::Percentiles { .. } => "search.aggregations.metrics.PercentilesAggregationBuilder",
        AggKind::MedianAbsoluteDeviation { .. } => {
            "search.aggregations.metrics.MedianAbsoluteDeviationAggregationBuilder"
        }
        AggKind::WeightedAvg(_) => "search.aggregations.metrics.WeightedAvgAggregationBuilder",
        AggKind::Matrix(_) => "search.aggregations.matrix.stats.MatrixStatsAggregationBuilder",
        AggKind::GeoBounds { .. } => "search.aggregations.metrics.GeoBoundsAggregationBuilder",
        AggKind::GeoCentroid => "search.aggregations.metrics.GeoCentroidAggregationBuilder",
        AggKind::Cardinality { .. } => "search.aggregations.metrics.CardinalityAggregationBuilder",
        AggKind::TopHits(_) => "search.aggregations.metrics.TopHitsAggregationBuilder",
        AggKind::Filter(_) => "search.aggregations.bucket.filter.FilterAggregationBuilder",
        AggKind::Missing => "search.aggregations.bucket.missing.MissingAggregationBuilder",
        AggKind::Global => "search.aggregations.bucket.global.GlobalAggregationBuilder",
        AggKind::Nested(_) => "search.aggregations.bucket.nested.NestedAggregationBuilder",
        AggKind::ReverseNested(_) => {
            "search.aggregations.bucket.nested.ReverseNestedAggregationBuilder"
        }
        AggKind::Joined(joined) if joined.is_down => "join.aggregations.ChildrenAggregationBuilder",
        AggKind::Joined(_) => "join.aggregations.ParentAggregationBuilder",
        AggKind::Composite(_) => "search.aggregations.bucket.composite.CompositeAggregationBuilder",
        _ => "search.aggregations.AggregationBuilder",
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
        AggKind::Grid(cells) => match cells.grid {
            Grid::Geohash => "GeoHashGridAggregatorFactory",
            Grid::Tile => "GeoTileGridAggregatorFactory",
            Grid::Hexagon => "GeoHexGridAggregatorFactory",
        },
        AggKind::RareTerms(_) => "RareTermsAggregatorFactory",
        AggKind::Significant(_) => "SignificantTermsAggregatorFactory",
        AggKind::Sampler(sampler) if sampler.each.is_some() => "DiversifiedAggregatorFactory",
        AggKind::Sampler(_) => "SamplerAggregatorFactory",
        AggKind::Joined(joined) if joined.is_down => "ChildrenAggregatorFactory",
        AggKind::Joined(_) => "ParentAggregatorFactory",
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
        AggKind::Joined(joined) if joined.is_down => "InternalChildren",
        AggKind::Joined(_) => "InternalParent",
        AggKind::AutoDates(_) => "InternalAutoDateHistogram",
        AggKind::Varied(_) => "InternalVariableWidthHistogram",
        AggKind::IpRange(_) => "InternalBinaryRange",
        AggKind::GeoDistance(_) => "InternalGeoDistance",
        AggKind::Adjacency(_) => "InternalAdjacencyMatrix",
        AggKind::Grid(cells) => match cells.grid {
            Grid::Geohash => "GeoHashGrid",
            Grid::Tile => "GeoTileGrid",
            Grid::Hexagon => "GeoHexGrid",
        },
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
