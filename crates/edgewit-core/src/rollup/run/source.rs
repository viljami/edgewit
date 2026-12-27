//! What a rollup job reads.

use std::sync::Arc;

use serde_json::Value;

use super::{failure, page::Reads};
use crate::{
    catalog::IndexMeta,
    engine::{
        Engine,
        peers::{Peers, aggregate},
    },
    fields,
    rollup::Job,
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
            let mut missing = Vec::new();
            for dimension in &job.dimensions {
                if fields::lookup(&index.mappings, &reads.dimension(dimension)).is_none() {
                    missing.push(format!("missing field {}", dimension.source_field()));
                }
            }
            for field in &job.metrics {
                let mut paths = field
                    .metrics
                    .iter()
                    .flat_map(|metric| reads.metrics(&field.source_field, *metric));
                if !paths.all(|path| fields::lookup(&index.mappings, &path).is_some()) {
                    missing.push(format!("missing field {}", field.source_field));
                }
            }
            if !missing.is_empty() {
                let missing = missing.join(", ");
                return Err(format!(
                    "Invalid mappings for index [{name}] because [{missing}]"
                ));
            }
        }
        Ok(reads)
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
