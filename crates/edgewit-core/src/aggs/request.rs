//! The `aggs` (or `aggregations`) of a search body (spec §5 v1 list), with OpenSearch's parse errors and positions.
//! What a field means for an aggregation is decided per shard (`resolve`).
//! <https://docs.opensearch.org/3.10/aggregations/>

use serde_json::Value;

use super::{body, calendar::Rounding, histogram::Frame, matrix::Matrix, value_type::ValueType};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind},
    painless::Definition,
    search::{derived::taken::Taken, query::Query},
};

/// One named aggregation and the aggregations nested in its buckets.
#[derive(Debug, Clone, PartialEq)]
pub struct Agg {
    pub name: String,
    pub kind: AggKind,
    pub source: Source,
    pub subs: Vec<Agg>,
    /// `meta`, shown as given in the aggregation's result.
    pub meta: Option<Value>,
}

/// Single-value and `stats` metrics, which keep a count, a sum, a minimum and a maximum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    Avg,
    Min,
    Max,
    Sum,
    Stats,
    /// `extended_stats`: `stats` with the sum of squares, variances and deviation bounds.
    ExtendedStats,
    ValueCount,
}

impl Metric {
    pub(crate) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "avg" => Self::Avg,
            "min" => Self::Min,
            "max" => Self::Max,
            "sum" => Self::Sum,
            "stats" => Self::Stats,
            "extended_stats" => Self::ExtendedStats,
            "value_count" => Self::ValueCount,
            _ => return None,
        })
    }
}

/// How `percentiles` remembers its values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sketch {
    /// `tdigest`, with its `compression`.
    Digest(f64),
    /// `hdr`, with the digits it keeps.
    Hdr(u8),
}

#[derive(Debug, Clone, PartialEq)]
pub enum AggKind {
    Metric(Metric),
    /// `percentiles`, or `percentile_ranks` of the values in `of` ([`super::digests`]).
    Percentiles {
        of: Vec<f64>,
        is_ranks: bool,
        keyed: bool,
        sketch: Sketch,
    },
    MedianAbsoluteDeviation {
        compression: f64,
    },
    /// Where the weights are read, by the aggregation [`super::weighted::weight`] inside it.
    WeightedAvg(Box<Source>),
    /// `scripted_metric`.
    Scripted(Box<super::scripted::Asked>),
    /// `matrix_stats`, whose fields are read by the aggregations [`super::matrix::readers`] inside it.
    Matrix(Box<Matrix>),
    GeoBounds {
        wraps: bool,
    },
    GeoCentroid,
    /// `precision`: the sketch precision `precision_threshold` gives (`distinct::precision`).
    Cardinality {
        precision: u32,
    },
    Terms {
        size: usize,
        min_doc_count: u64,
        order: Vec<Order>,
        options: Box<super::terms::Options>,
    },
    Histogram {
        interval: f64,
        offset: f64,
        frame: Box<Frame>,
    },
    DateHistogram {
        interval: Option<Interval>,
        /// How many milliseconds after its interval starts a bucket does.
        offset: i64,
        /// `time_zone`: where the buckets' local times are.
        zone: super::zone::Zone,
        frame: Box<Frame>,
    },
    /// `range`, or `date_range` with the `time_zone` its date bounds are read and shown in.
    Range {
        ranges: Vec<RangeSpec>,
        keyed: bool,
        dates: Option<super::zone::Zone>,
    },
    IpRange(super::ip_range::IpRanges),
    GeoDistance(Box<super::geo_distance::Rings>),
    /// `geohash_grid`, `geotile_grid` or `geohex_grid`.
    Grid(super::grid::Cells),
    RareTerms(super::rare_terms::Rare),
    /// `significant_terms` or `significant_text`.
    Significant(Box<super::significant::Significant>),
    /// `sampler` or `diversified_sampler`.
    Sampler(super::sample::Sampler),
    /// `children` or `parent`.
    Joined(super::joined::Joined),
    AutoDates(super::auto_dates::AutoDates),
    Varied(super::varied::Varied),
    Adjacency(Box<super::adjacency::Matrix>),
    /// The best documents of the bucket (T-153). The aggregation engine never sees it: `top_hits::strip` takes it
    /// out, and `top_hits::fill` runs it as a search of the bucket's documents.
    TopHits(Box<crate::search::request::SearchRequest>),
    /// The documents a query matches.
    Filter(Box<Query>),
    /// The documents without a value.
    Missing,
    /// Every document of the index, whatever the search's query.
    Global,
    /// One bucket per query.
    Filters(super::filters::Filters),
    /// Buckets keyed by several sources; run as a chain of their aggregations (`composite::expand`).
    Composite(Box<super::composite::Composite>),
    /// The objects at a `nested` field's path, each a document of its own to the aggregations inside.
    Nested(String),
    /// Back from objects to the ones at a path that hold them, or to their documents.
    ReverseNested(Option<String>),
    /// One that works on the results of others, once they are there.
    Pipeline(Box<super::pipeline::Pipeline>),
}

impl AggKind {
    /// The type name as the request spells it.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Metric(Metric::Avg) => "avg",
            Self::Metric(Metric::Min) => "min",
            Self::Metric(Metric::Max) => "max",
            Self::Metric(Metric::Sum) => "sum",
            Self::Metric(Metric::Stats) => "stats",
            Self::Metric(Metric::ExtendedStats) => "extended_stats",
            Self::Metric(Metric::ValueCount) => "value_count",
            Self::Percentiles { is_ranks: true, .. } => "percentile_ranks",
            Self::Percentiles { .. } => "percentiles",
            Self::MedianAbsoluteDeviation { .. } => "median_absolute_deviation",
            Self::WeightedAvg(_) => "weighted_avg",
            Self::Scripted(_) => super::scripted::NAME,
            Self::Matrix(_) => "matrix_stats",
            Self::GeoBounds { .. } => "geo_bounds",
            Self::GeoCentroid => "geo_centroid",
            Self::Cardinality { .. } => "cardinality",
            Self::Terms { .. } => "terms",
            Self::Histogram { .. } => "histogram",
            Self::DateHistogram { .. } => "date_histogram",
            Self::Range { dates: None, .. } => "range",
            Self::Range { dates: Some(_), .. } => "date_range",
            Self::IpRange(_) => "ip_range",
            Self::GeoDistance(_) => "geo_distance",
            Self::Grid(cells) => cells.name(),
            Self::RareTerms(_) => "rare_terms",
            Self::Significant(asked) => asked.name(),
            Self::Sampler(sampler) if sampler.each.is_none() => super::sample::NAME,
            Self::Sampler(_) => super::sample::DIVERSIFIED,
            Self::Joined(joined) => joined.name(),
            Self::AutoDates(_) => super::auto_dates::NAME,
            Self::Varied(_) => super::varied::NAME,
            Self::Adjacency(_) => "adjacency_matrix",
            Self::Composite(composite) if composite.multi.is_some() => "multi_terms",
            Self::Composite(_) => "composite",
            Self::TopHits(_) => "top_hits",
            Self::Filter(_) => "filter",
            Self::Missing => "missing",
            Self::Global => "global",
            Self::Filters(_) => "filters",
            Self::Nested(_) => "nested",
            Self::ReverseNested(_) => "reverse_nested",
            Self::Pipeline(pipeline) => pipeline.kind.name(),
        }
    }

    /// Where the buckets of a `date_histogram` start.
    #[must_use]
    pub fn rounding(&self) -> Option<Rounding<'_>> {
        match self {
            Self::DateHistogram {
                interval: Some(interval),
                offset,
                zone,
                ..
            } => Some(Rounding {
                interval: *interval,
                offset: *offset,
                zone,
            }),
            _ => None,
        }
    }

    /// Whether the aggregation has buckets, and so may nest others.
    #[must_use]
    pub fn has_buckets(&self) -> bool {
        if let Self::Significant(asked) = self {
            return asked.texts.is_none();
        }
        matches!(
            self,
            Self::Terms { .. }
                | Self::Histogram { .. }
                | Self::DateHistogram { .. }
                | Self::Range { .. }
                | Self::IpRange(_)
                | Self::GeoDistance(_)
                | Self::Grid(_)
                | Self::RareTerms(_)
                | Self::AutoDates(_)
                | Self::Varied(_)
                | Self::Adjacency(_)
                | Self::Filters(_)
                | Self::Composite(_)
        ) || self.is_single()
    }

    /// How many numbers it shows that buckets can be ordered by.
    #[must_use]
    pub fn measures(&self) -> Measures {
        match self {
            Self::Metric(Metric::Stats | Metric::ExtendedStats) | Self::Percentiles { .. } => {
                Measures::Several
            }
            Self::Metric(_)
            | Self::Cardinality { .. }
            | Self::MedianAbsoluteDeviation { .. }
            | Self::WeightedAvg(_) => Measures::One,
            _ => Measures::None,
        }
    }

    /// Whether the aggregation has one bucket, shown as it is.
    #[must_use]
    pub fn is_single(&self) -> bool {
        matches!(
            self,
            Self::Filter(_)
                | Self::Sampler(_)
                | Self::Joined(_)
                | Self::Missing
                | Self::Global
                | Self::Nested(_)
                | Self::ReverseNested(_)
        )
    }
}

/// See [`AggKind::measures`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measures {
    /// Its `value`.
    One,
    /// Each under a name, such as `max` or `99.0`.
    Several,
    None,
}

/// The score that a script sees which gives the values of an aggregation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scoring {
    /// That of the document.
    #[default]
    Real,
    /// 0, as in a `multi_terms` and a `weighted_avg`.
    Zero,
    /// None: a `composite` refuses to give it.
    Refused,
}

/// Where an aggregation reads its values: a field, a value for documents without one, and a date `format`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Source {
    pub field: Option<String>,
    /// What gives the values, or makes others of those of the field.
    pub script: Option<Definition>,
    /// The derived field that gives them, in the place of `field` ([`crate::search::derived`]).
    pub derived: Option<Taken>,
    /// Which score the script sees.
    pub scoring: Scoring,
    pub missing: Option<Value>,
    pub format: Option<String>,
    /// What the values are taken for.
    pub value_type: Option<ValueType>,
    /// `extended_stats`' `sigma`, the number of standard deviations its bounds lie from the average (default 2).
    pub sigma: Option<f64>,
    /// Whether the documents without a value have a bucket of their own: `missing_bucket` of a `composite`.
    pub has_missing: bool,
}

/// A bucket order: by key, by document count, or by a metric of a nested aggregation (`name` or `name.stat`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    Key { ascending: bool },
    Count { ascending: bool },
    Metric { path: String, ascending: bool },
}

/// A `date_histogram` interval: a calendar unit, or a fixed number of milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interval {
    Calendar(Calendar),
    Fixed(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Calendar {
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

/// One `range` entry; `from` is inclusive, `to` exclusive.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RangeSpec {
    pub key: Option<String>,
    pub from: Option<Value>,
    pub to: Option<Value>,
}

/// The aggregations of `field`, the `aggs` (or `aggregations`) of a search body.
///
/// # Errors
///
/// OpenSearch's `parsing_exception`, `x_content_parse_exception`, `illegal_argument_exception` and
/// `aggregation_initialization_exception` (a metric with nested aggregations).
pub fn parse(field: &Field) -> Result<Vec<Agg>, IndexError> {
    let Kind::Object(entries) = &field.value.kind else {
        return Err(IndexError::parsing(
            format!(
                "Unknown key for a {} in [{}].",
                field.value.token(),
                field.name
            ),
            field.value.pos,
        ));
    };
    entries.iter().map(entry_agg).collect()
}

fn entry_agg(entry: &Field) -> Result<Agg, IndexError> {
    let Kind::Object(parts) = &entry.value.kind else {
        return Err(IndexError::parsing(
            format!(
                "Expected [START_OBJECT] under [{}], but got a [{}] in [{}]",
                entry.name,
                entry.value.token(),
                entry.name
            ),
            entry.value.pos,
        ));
    };
    let mut typed: Option<(&str, AggKind, Source)> = None;
    let mut subs = Vec::new();
    let mut meta = None;
    for part in parts {
        match part.name.as_str() {
            "aggs" | "aggregations" => subs = parse(part)?,
            "meta" => meta = Some(part.value.to_value()),
            name => {
                if let Some((first, _, _)) = &typed {
                    return Err(IndexError::parsing(
                        format!(
                            "Found two aggregation type definitions in [{}]: [{first}] and [{name}]",
                            entry.name
                        ),
                        part.value.pos,
                    ));
                }
                let (kind, source) = if name == "top_hits" {
                    (super::top_hits::parse(&part.value)?, Source::default())
                } else if name == "composite" {
                    (super::composite::parse(&part.value)?, Source::default())
                } else if name == "multi_terms" {
                    (
                        super::multi_terms::parse(&entry.name, &part.value)?,
                        Source::default(),
                    )
                } else if name == "filters" {
                    (
                        super::filters::parse(&entry.name, &part.value)?,
                        Source::default(),
                    )
                } else if let Some(kind) = super::filter::parse(name, &entry.name, &part.value)? {
                    (kind, Source::default())
                } else if let Some(kind) = super::sample::parse(name, &entry.name, &part.value)? {
                    (kind, Source::default())
                } else if let Some(kind) = super::joined::parse(name, &entry.name, &part.value)? {
                    (kind, Source::default())
                } else if let Some(kind) = super::pipeline::parse(name, &entry.name, &part.value)? {
                    (kind, Source::default())
                } else if let Some(kind) = super::nested::parse(name, &entry.name, &part.value)? {
                    (kind, Source::default())
                } else {
                    body::body(name, &entry.name, &part.value)?
                };
                typed = Some((name, kind, source));
            }
        }
    }
    let Some((_, kind, source)) = typed else {
        return Err(IndexError::parsing(
            format!("Missing definition for aggregation [{}]", entry.name),
            entry.value.pos,
        ));
    };
    if matches!(kind, AggKind::Pipeline(_)) && !subs.is_empty() {
        return Err(IndexError::illegal_argument(format!(
            "Aggregation [{}] cannot define sub-aggregations",
            entry.name
        )));
    }
    if matches!(kind, AggKind::Scripted(_)) {
        // OpenSearch takes them, and shows nothing of them.
        subs.clear();
    }
    if !kind.has_buckets() && !subs.is_empty() {
        return Err(IndexError::of(
            ErrorKind::AggregationInitializationException,
            format!(
                "Aggregator [{}] of type [{}] cannot accept sub-aggregations",
                entry.name,
                kind.name()
            ),
        ));
    }
    super::nested::check_subs(&kind, &subs)?;
    if let AggKind::WeightedAvg(source) = &kind {
        subs.push(super::weighted::weight(source));
    }
    if let AggKind::Matrix(matrix) = &kind {
        subs.extend(super::matrix::readers(matrix));
    }
    Ok(Agg {
        name: entry.name.clone(),
        kind,
        source,
        subs,
        meta,
    })
}

#[cfg(test)]
mod tests;
