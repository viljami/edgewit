//! Pipeline aggregations (M11, ADR 0148), which work on what other aggregations found. They run last, on the rendered
//! results, from the innermost buckets out: a parent pipeline (`derivative`, `bucket_script`, `bucket_sort`…) changes the
//! buckets around it, and a sibling one (`max_bucket`, `stats_bucket`…) sums up the buckets of an aggregation beside it.
//! <https://docs.opensearch.org/3.10/aggregations/pipeline/index/>

use serde_json::{Map, Value};

pub use arrange::arrange;
pub use parse::parse;

use super::{
    composite,
    decimal::Decimal,
    plan::Plan,
    request::{Agg, AggKind},
};
use crate::{error::IndexError, painless::Definition, scripts::Shelf};
use buckets::Row;
use coming::Parent;

/// One pipeline aggregation: what it computes and the `buckets_path` it reads, by variable name (`_value` for a
/// single path).
#[derive(Debug, Clone, PartialEq)]
pub struct Pipeline {
    pub kind: Kind,
    pub paths: Vec<(String, String)>,
    /// `skip` (the default) or `insert_zeros`.
    pub insert_zeros: bool,
    /// How `value_as_string` shows the value.
    pub format: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// `unit`: the milliseconds of one unit of the x axis, to show `normalized_value`.
    Derivative {
        unit: Option<f64>,
    },
    CumulativeSum,
    SerialDiff {
        lag: usize,
    },
    MovingAvg(averages::MovingAvg),
    MovingFn {
        script: Definition,
        window: usize,
        shift: i64,
    },
    BucketScript(Definition),
    BucketSelector(Definition),
    /// The paths of the pipeline are what it sorts by, each with whether it does from the largest.
    BucketSort {
        descending: Vec<bool>,
        from: usize,
        size: Option<usize>,
    },
    Sibling(Sibling),
}

/// A sibling pipeline: what it shows of the buckets of the aggregation its path starts with.
#[derive(Debug, Clone, PartialEq)]
pub enum Sibling {
    Min,
    Max,
    Avg,
    Sum,
    Stats,
    ExtendedStats { sigma: f64 },
    Percentiles { percents: Vec<f64>, keyed: bool },
}

impl Kind {
    /// The type name as the request spells it.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Derivative { .. } => "derivative",
            Self::CumulativeSum => "cumulative_sum",
            Self::SerialDiff { .. } => "serial_diff",
            Self::MovingAvg(_) => "moving_avg",
            Self::MovingFn { .. } => "moving_fn",
            Self::BucketScript(_) => "bucket_script",
            Self::BucketSelector(_) => "bucket_selector",
            Self::BucketSort { .. } => "bucket_sort",
            Self::Sibling(Sibling::Min) => "min_bucket",
            Self::Sibling(Sibling::Max) => "max_bucket",
            Self::Sibling(Sibling::Avg) => "avg_bucket",
            Self::Sibling(Sibling::Sum) => "sum_bucket",
            Self::Sibling(Sibling::Stats) => "stats_bucket",
            Self::Sibling(Sibling::ExtendedStats { .. }) => "extended_stats_bucket",
            Self::Sibling(Sibling::Percentiles { .. }) => "percentiles_bucket",
        }
    }
}

/// Where a bucket that shows by key says its place, until the pipelines have run: a JSON object does not keep the order.
pub(super) const PLACE: &str = " place";

/// The pipeline `agg` is, if it is one.
fn of(agg: &Agg) -> Option<&Pipeline> {
    match &agg.kind {
        AggKind::Pipeline(pipeline) => Some(pipeline),
        _ => None,
    }
}

/// Whether a pipeline is among `aggs`, at any depth.
pub(super) fn has(aggs: &[Agg]) -> bool {
    aggs.iter().any(|agg| of(agg).is_some() || has(&agg.subs))
}

/// Runs the pipelines of `aggs` on their results in `rendered`, the finished `aggregations` object. `scripts` are the stored
/// ones, which a pipeline may name, and `plans` say how `aggs` show their values.
///
/// # Errors
///
/// OpenSearch's `search_phase_execution_exception` for a path that leads to no number, a script that fails, and a
/// pipeline of buckets inside an aggregation with a single one.
pub fn run(
    (aggs, plans): (&[Agg], &[Plan]),
    rendered: &mut Map<String, Value>,
    scripts: &Shelf,
) -> Result<(), IndexError> {
    if !has(aggs) {
        return Ok(());
    }
    level((aggs, plans), rendered, scripts)
        .and_then(|()| {
            aggs.iter().try_for_each(|agg| match of(agg) {
                Some(pipeline) => beside(agg, pipeline, aggs, rendered),
                None => Ok(()),
            })
        })
        .map_err(IndexError::in_reduce)
}

/// Runs the pipelines inside each aggregation of `aggs`, but not those among `aggs`.
fn level(
    (aggs, plans): (&[Agg], &[Plan]),
    rendered: &mut Map<String, Value>,
    scripts: &Shelf,
) -> Result<(), IndexError> {
    for (at, agg) in aggs.iter().enumerate() {
        if composite::is_chain(agg) {
            continue;
        }
        let (subs, plans_of_subs) = composite::planned_subs(aggs, plans, at);
        if !has(subs) {
            continue;
        }
        let Some(Value::Object(shown)) = rendered.get_mut(&agg.name) else {
            continue;
        };
        if agg.kind.is_single() {
            level((subs, plans_of_subs), shown, scripts)?;
            for sub in subs {
                if let Some(pipeline) = of(sub) {
                    beside(sub, pipeline, subs, shown)?;
                }
            }
            continue;
        }
        let interval = shown.get("interval").and_then(Value::as_str);
        let interval = interval.unwrap_or_default().to_owned();
        let parent = Parent {
            agg,
            subs,
            plan: plans.get(at),
            interval: &interval,
        };
        let Some(buckets) = shown.get_mut("buckets") else {
            continue;
        };
        let is_keyed = buckets.is_object();
        let mut rows = Row::all(buckets.take());
        for row in &mut rows {
            level((subs, plans_of_subs), &mut row.bucket, scripts)?;
        }
        for sub in subs {
            match of(sub) {
                Some(pipeline) if matches!(pipeline.kind, Kind::Sibling(_)) => {
                    for row in &mut rows {
                        beside(sub, pipeline, subs, &mut row.bucket)?;
                    }
                }
                Some(pipeline) => parent::run((sub, pipeline), scripts, parent, &mut rows)?,
                None => {}
            }
        }
        *buckets = Row::shown(rows, is_keyed);
    }
    Ok(())
}

/// Adds the result of `pipeline`, the aggregation `agg` of `aggs`, to `rendered`, their results in one bucket.
fn beside(
    agg: &Agg,
    pipeline: &Pipeline,
    aggs: &[Agg],
    rendered: &mut Map<String, Value>,
) -> Result<(), IndexError> {
    let Kind::Sibling(sibling) = &pipeline.kind else {
        return Err(IndexError::of(
            crate::error::ErrorKind::ClassCastException,
            format!(
                "[{}] works on the buckets around it, and the aggregation around [{}] has a single one",
                pipeline.kind.name(),
                agg.name
            ),
        ));
    };
    let shown = sibling::show(sibling, pipeline, aggs, rendered)?;
    rendered.insert(agg.name.clone(), with_meta(agg, shown));
    Ok(())
}

/// The result `shown` of `agg` with its `meta`.
fn with_meta(agg: &Agg, mut shown: Map<String, Value>) -> Value {
    if let Some(meta) = &agg.meta {
        shown.insert("meta".into(), meta.clone());
    }
    Value::Object(shown)
}

impl Pipeline {
    /// `{"value": value}`, with `value_as_string` when the pipeline has a `format`.
    fn single(&self, value: f64) -> Map<String, Value> {
        let mut shown = Map::new();
        self.add(&mut shown, "value", value);
        shown
    }

    /// Adds `value` as `name`, and as text when the pipeline has a `format`; one that is not finite is `null`.
    fn add(&self, shown: &mut Map<String, Value>, name: &str, value: f64) {
        shown.insert(name.to_owned(), super::render::number(value));
        if let Some(format) = &self.format
            && value.is_finite()
        {
            shown.insert(format!("{name}_as_string"), format.show(value).into());
        }
    }
}

mod arrange;
mod averages;
mod buckets;
pub(super) mod class;
mod coming;
mod parent;
mod parse;
mod path;
mod sibling;

#[cfg(test)]
mod tests;
