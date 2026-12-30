//! Checks the pipelines of a request as OpenSearch's validation does, and puts each after the ones it reads.

use super::{
    Kind, class, of,
    path::{Step, steps},
};
use crate::{
    aggs::request::{Agg, AggKind},
    error::{ErrorKind, IndexError},
};

/// Checks every pipeline of `aggs` and orders those of each level, so that one that reads another runs after it.
///
/// # Errors
///
/// `action_request_validation_exception` with everything wrong, and `aggregation_execution_exception` for a path that
/// does not parse.
pub fn arrange(aggs: &mut [Agg]) -> Result<(), IndexError> {
    let mut failures = Vec::new();
    level(aggs, None, &mut failures)?;
    children(aggs, &mut failures)?;
    if failures.is_empty() {
        Ok(())
    } else {
        Err(IndexError::validations(&failures))
    }
}

fn children(aggs: &mut [Agg], failures: &mut Vec<String>) -> Result<(), IndexError> {
    for agg in aggs {
        level(&mut agg.subs, Some(&agg.kind), failures)?;
        children(&mut agg.subs, failures)?;
    }
    Ok(())
}

/// Orders and checks the pipelines of `aggs`, the sub-aggregations of `parent`.
fn level(
    aggs: &mut [Agg],
    parent: Option<&AggKind>,
    failures: &mut Vec<String>,
) -> Result<(), IndexError> {
    let places: Vec<usize> = (0..aggs.len())
        .filter(|&at| of(&aggs[at]).is_some())
        .collect();
    let mut order = Order {
        aggs,
        done: Vec::new(),
        open: Vec::new(),
    };
    for &place in &places {
        if let Err(err) = order.visit(place) {
            if err.kind != ErrorKind::IllegalArgumentException {
                return Err(err);
            }
            failures.push(err.reason);
            return Ok(());
        }
    }
    let ordered: Vec<Agg> = order.done.iter().map(|&at| aggs[at].clone()).collect();
    for agg in &ordered {
        check(agg, aggs, parent, failures);
    }
    for (place, agg) in places.into_iter().zip(ordered) {
        aggs[place] = agg;
    }
    Ok(())
}

/// A walk of the pipelines among `aggs` along their paths.
struct Order<'a> {
    aggs: &'a [Agg],
    /// The places of the pipelines, each after those it reads.
    done: Vec<usize>,
    /// Those the walk is in.
    open: Vec<usize>,
}

impl Order<'_> {
    fn visit(&mut self, place: usize) -> Result<(), IndexError> {
        let agg = &self.aggs[place];
        if self.open.contains(&place) {
            return Err(IndexError::illegal_argument(format!(
                "Cyclical dependency found with pipeline aggregator [{}]",
                agg.name
            )));
        }
        let Some(pipeline) = of(agg).filter(|_| !self.done.contains(&place)) else {
            return Ok(());
        };
        self.open.push(place);
        for (_, path) in &pipeline.paths {
            let steps = steps(path)?;
            if path == "_count" || path == "_key" {
                continue;
            }
            let first = self.aggs.iter().position(|agg| agg.name == steps[0].name);
            match first {
                Some(first) if of(&self.aggs[first]).is_some() => self.visit(first)?,
                Some(first) => follow(&self.aggs[first], path, &steps[1..])?,
                None => {
                    return Err(IndexError::illegal_argument(format!(
                        "No aggregation found for path [{path}]"
                    )));
                }
            }
        }
        self.open.pop();
        self.done.push(place);
        Ok(())
    }
}

/// Checks that the `rest` of `path` names aggregations inside `agg`, the last of them maybe a pipeline.
fn follow(agg: &Agg, path: &str, rest: &[Step]) -> Result<(), IndexError> {
    let mut agg = agg;
    for (at, step) in rest.iter().enumerate() {
        let is_last = at + 1 == rest.len();
        if is_last && (step.name.eq_ignore_ascii_case("_key") || step.name == "_count") {
            return Ok(());
        }
        agg = agg
            .subs
            .iter()
            .find(|sub| sub.name == step.name && (is_last || of(sub).is_none()))
            .ok_or_else(|| {
                IndexError::illegal_argument(format!(
                    "No aggregation [{}] found for path [{path}]",
                    step.name
                ))
            })?;
    }
    Ok(())
}

/// Checks where the pipeline `agg`, one of `aggs`, is.
fn check(agg: &Agg, aggs: &[Agg], parent: Option<&AggKind>, failures: &mut Vec<String>) {
    let Some(pipeline) = of(agg) else {
        return;
    };
    let (kind, name) = (pipeline.kind.name(), &agg.name);
    match &pipeline.kind {
        Kind::Sibling(_) => {
            let path = pipeline.paths.first().map_or("", |(_, path)| path.as_str());
            failures.extend(beside(name, path, aggs));
        }
        Kind::BucketScript(_) | Kind::BucketSelector(_) | Kind::BucketSort { .. } => {
            if parent.is_none() {
                failures.push(format!(
                    "{kind} aggregation [{name}] must be declared inside of another aggregation"
                ));
            }
            if matches!(
                pipeline.kind,
                Kind::BucketSort {
                    from: 0,
                    size: None,
                    ..
                }
            ) && pipeline.paths.is_empty()
            {
                failures.push(format!(
                    "[{name}] is configured to perform nothing. Please set either of [sort, size, from] to use \
                     bucket_sort"
                ));
            }
        }
        _ => {
            if let Kind::MovingAvg(asked) = &pipeline.kind
                && let (true, Some(class)) = (asked.fits, asked.model.fixed())
            {
                failures.push(format!(
                    "The [org.opensearch.search.aggregations.pipeline.{class}@0] model cannot be minimized for \
                     aggregation [{name}]"
                ));
            }
            if let Some(AggKind::Histogram { frame, .. } | AggKind::DateHistogram { frame, .. }) =
                parent
            {
                if frame.min_doc_count != 0 {
                    failures.push(format!(
                        "parent histogram of {kind} aggregation [{name}] must have min_doc_count of 0"
                    ));
                }
            } else if !matches!(parent, Some(AggKind::AutoDates(_))) {
                let tail = if parent.is_none() {
                    " but doesn't have a parent"
                } else {
                    ""
                };
                failures.push(format!(
                    "{kind} aggregation [{name}] must have a histogram, date_histogram or auto_date_histogram as \
                     parent{tail}"
                ));
            }
        }
    }
}

/// What is wrong with `path`, that of the sibling pipeline `name` among `aggs`.
fn beside(name: &str, path: &str, aggs: &[Agg]) -> Option<String> {
    let first = path.split(['>', '.']).next().unwrap_or_default();
    let Some(found) = aggs
        .iter()
        .find(|agg| agg.name == first && of(agg).is_none())
    else {
        return Some(format!(
            "buckets_path aggregation does not exist for aggregation [{name}]: {path}"
        ));
    };
    let has_many = found.kind.has_buckets()
        && !found.kind.is_single()
        && !matches!(&found.kind, AggKind::Composite(composite) if composite.multi.is_none());
    (!has_many).then(|| {
        format!(
            "The first aggregation in buckets_path must be a multi-bucket aggregation for aggregation [{name}] found \
             :org.opensearch.{} for buckets path: {path}",
            class::builder(&found.kind)
        )
    })
}
