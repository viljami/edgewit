//! What a rollup job reads.

use std::sync::Arc;

use serde_json::Value;

use super::{failure, intervals, page::Reads, target::owners};
use crate::{
    catalog::IndexMeta,
    engine::{
        Engine,
        peers::{Peers, aggregate},
    },
    fields,
    rollup::{Dimension, Job, Metric, MetricField},
    search,
};

/// This node's shards of the source, or on a node of a cluster the source on every node.
pub struct Source<'a> {
    expr: &'a str,
    indices: Vec<IndexMeta>,
    targets: Vec<search::Target>,
    pub peers: Option<Arc<dyn Peers>>,
}

impl<'a> Source<'a> {
    /// The indices of `expr`.
    ///
    /// # Errors
    ///
    /// There is none.
    pub fn of(engine: &Engine, expr: &'a str) -> Result<Self, String> {
        let peers = engine.peers();
        let (mut indices, targets): (Vec<IndexMeta>, _) = if peers.is_some() {
            let names = engine.catalog().resolve(expr).unwrap_or_default();
            let metas = names.iter().filter_map(|name| engine.catalog().get(name));
            (metas.collect(), Vec::new())
        } else {
            let targets = engine.targets(expr).unwrap_or_default();
            (
                targets.iter().map(|(meta, _)| meta.clone()).collect(),
                targets,
            )
        };
        if indices.is_empty() {
            return Err(format!("No indices found for [{expr}]"));
        }
        indices.sort_by(|one, other| one.name.cmp(&other.name));
        indices.dedup_by(|one, other| one.name == other.name);
        Ok(Self {
            expr,
            indices,
            targets,
            peers,
        })
    }

    /// The first index, whose mappings the target's follow.
    pub fn first(&self) -> &IndexMeta {
        &self.indices[0]
    }

    /// How `job` reads the indices.
    ///
    /// # Errors
    ///
    /// An index lacks a field of the job, or some but not all of the indices are rollup indices.
    pub fn reads(&self, job: &Job) -> Result<Reads, String> {
        let reads = Reads {
            rolled_up: self.first().settings.rollup_index,
        };
        for index in &self.indices {
            let name = &index.name;
            if index.settings.rollup_index != reads.rolled_up {
                return Err(format!(
                    "Source index [{name}] and [{}] are not both rollup indices",
                    self.first().name
                ));
            }
            let missing = missing(job, |field| has_field(index, field));
            if !missing.is_empty() {
                let missing: Vec<String> = missing
                    .iter()
                    .map(|field| format!("missing field {field}"))
                    .collect();
                return Err(format!(
                    "Invalid mappings for index [{name}] because [{}]",
                    missing.join(", ")
                ));
            }
            if reads.rolled_up {
                check_kept(index, job, reads)?;
            }
        }
        if reads.rolled_up {
            for index in &self.indices {
                intervals::check(index, job)?;
            }
            self.check_thresholds(job)?;
        }
        Ok(reads)
    }

    /// Refuses a job with another `precision_threshold` than those that made the source: sketches of different precisions
    /// do not merge.
    fn check_thresholds(&self, job: &Job) -> Result<(), String> {
        let kept = self.indices.iter().flat_map(owners);
        let kept: Vec<MetricField> = kept
            .filter_map(|(_, made)| MetricField::all(&made["metrics"]))
            .flatten()
            .collect();
        let mut others = Vec::new();
        for field in &job.metrics {
            let name = &field.source_field;
            let made = kept.iter().filter(|kept| kept.source_field == *name);
            let made = made.filter_map(MetricField::threshold);
            if let Some(wanted) = field.threshold()
                && let Some(made) = made.into_iter().find(|made| *made != wanted)
            {
                others.push(format!(
                    "field [{name}]: source uses precisionThreshold {made}, but target specifies precisionThreshold {wanted}"
                ));
            }
        }
        if others.is_empty() {
            return Ok(());
        }
        Err(format!(
            "Cardinality precisionThreshold mismatch for {}. Use matching precisionThreshold values for multi-tier \
             rollup compatibility.",
            others.join("; ")
        ))
    }

    /// The aggregations of the search `body` of the source, which has no hits.
    ///
    /// # Errors
    ///
    /// The search's failure reason.
    pub fn query(&self, body: &Value) -> Result<Value, String> {
        let answer = aggregate(self.peers.as_deref(), self.expr, &self.targets, body);
        if self.peers.is_some() {
            return answer.map_err(failure::told);
        }
        answer
    }
}

/// The fields of `job` for which `is_there` says no: those of its dimensions, then those of its metrics.
fn missing(job: &Job, is_there: impl Fn(&str) -> bool) -> Vec<&str> {
    let dimensions = job.dimensions.iter().map(Dimension::source_field);
    let metrics = job.metrics.iter().map(|field| field.source_field.as_str());
    let fields = dimensions.chain(metrics);
    fields.filter(|field| !is_there(field)).collect()
}

/// Whether `index` has the field or the object `path`.
fn has_field(index: &IndexMeta, path: &str) -> bool {
    let is_in = |field: &String| {
        let rest = field.strip_prefix(path);
        rest.is_some_and(|rest| rest.starts_with('.'))
    };
    fields::lookup(&index.mappings, path).is_some() || index.mappings.properties.keys().any(is_in)
}

/// Refuses a job that needs what the jobs that made the rollup index `index` did not keep.
fn check_kept(index: &IndexMeta, job: &Job, reads: Reads) -> Result<(), String> {
    let has = |path: &String| fields::lookup(&index.mappings, path).is_some();
    let dimensions = job.dimensions.iter();
    let dimensions = dimensions.filter(|dimension| !has(&reads.dimension(dimension)));
    let dimensions: Vec<&str> = dimensions.map(Dimension::source_field).collect();
    if !dimensions.is_empty() {
        return Err(format!(
            "Cannot rollup on dimension fields [{}] that don't exist in source rollup",
            dimensions.join(", ")
        ));
    }
    let (mut fields, mut metrics) = (Vec::new(), Vec::new());
    for field in &job.metrics {
        let name = &field.source_field;
        let is_kept = |metric: &Metric| reads.metrics(name, *metric).iter().all(has);
        let others = field.metrics.iter().filter(|metric| !is_kept(metric));
        let others: Vec<&str> = others.map(|metric| metric.name()).collect();
        if Metric::ALL.iter().any(is_kept) {
            metrics.extend(others);
        } else {
            fields.push(name.as_str());
        }
    }
    if !fields.is_empty() {
        return Err(format!(
            "Cannot rollup on metric fields [{}] that don't exist in source rollup",
            fields.join(", ")
        ));
    }
    if !metrics.is_empty() {
        return Err(format!(
            "Target rollup requests metrics [{}] that are not available in source rollup",
            metrics.join(", ")
        ));
    }
    Ok(())
}
