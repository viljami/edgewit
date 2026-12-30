//! The stored search pipelines, kept as their bodies in `<data_dir>/search_pipelines.json`, which goes to every node with
//! the other metadata files (ADR 0022).

use std::{
    path::Path,
    sync::{Arc, OnceLock},
};

use serde_json::{Map, Value};

use super::{Pipeline, counts::Counts};
use crate::{
    catalog::glob_matches,
    error::{ErrorKind, IndexError},
    scripts::Scripts,
    template::store::Store,
};

/// Where the pipelines are kept, under `data_dir`.
pub const FILE: &str = "search_pipelines.json";

/// The stored pipelines, by id.
#[derive(Debug)]
pub struct Pipelines {
    bodies: Store<Value>,
    /// The stored scripts, once the node has them.
    scripts: OnceLock<Arc<Scripts>>,
    counts: Arc<Counts>,
}

impl Pipelines {
    /// The pipelines in `data_dir`.
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            bodies: Store::new(data_dir, FILE),
            scripts: OnceLock::new(),
            counts: Arc::default(),
        }
    }

    /// Lets the processors run the stored `scripts`.
    pub fn use_scripts(&self, scripts: &Arc<Scripts>) {
        self.scripts.get_or_init(|| Arc::clone(scripts));
    }

    /// Parses `body` as the pipeline `id`, without storing it.
    ///
    /// # Errors
    ///
    /// Those of [`Pipeline::parse`].
    pub fn parse(&self, id: &str, body: &Value) -> Result<Pipeline, IndexError> {
        let mut pipeline = Pipeline::parse(id, body, self.scripts.get())?;
        pipeline.counted.counts = Arc::clone(&self.counts);
        Ok(pipeline)
    }

    /// `search_pipeline` of `_nodes/stats`: how often each pipeline and each of its processors ran on this node.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the pipelines cannot be read.
    pub fn stats(&self) -> Result<Value, IndexError> {
        Ok(self.counts.shown(&self.get(None)?))
    }

    /// Stores `body` as the pipeline `id`, in place of one of that id.
    ///
    /// # Errors
    ///
    /// Those of [`Pipeline::parse`]; `i_o_exception`.
    pub fn put(&self, id: &str, body: Value) -> Result<(), IndexError> {
        self.parse(id, &body)?;
        self.bodies.change(|pipelines| {
            pipelines.insert(id.to_owned(), body);
            Ok(())
        })
    }

    /// The bodies of the pipelines `ids` selects (a comma list of ids and `*` globs; every one when `None`), by id.
    ///
    /// # Errors
    ///
    /// `i_o_exception` when the pipelines cannot be read.
    pub fn get(&self, ids: Option<&str>) -> Result<Map<String, Value>, IndexError> {
        let selected =
            |id: &str| ids.is_none_or(|ids| ids.split(',').any(|part| glob_matches(part, id)));
        let mut guard = self.bodies.lock();
        let pipelines = self.bodies.loaded(&mut guard)?.iter();
        Ok(pipelines
            .filter(|(id, _)| selected(id))
            .map(|(id, body)| (id.clone(), body.clone()))
            .collect())
    }

    /// The pipeline `id`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` when there is none; `i_o_exception` when the pipelines cannot be read.
    pub fn pipeline(&self, id: &str) -> Result<Pipeline, IndexError> {
        let mut guard = self.bodies.lock();
        match self.bodies.loaded(&mut guard)?.get(id) {
            Some(body) => self.parse(id, body),
            None => Err(IndexError::illegal_argument(format!(
                "Pipeline {id} is not defined"
            ))),
        }
    }

    /// Deletes the pipeline `id`, or those that a `*` glob selects.
    ///
    /// # Errors
    ///
    /// 404 `resource_not_found_exception` when nothing matches; `i_o_exception`.
    pub fn delete(&self, id: &str) -> Result<(), IndexError> {
        self.bodies.change(|pipelines| {
            let before = pipelines.len();
            pipelines.retain(|name, _| !glob_matches(id, name));
            if pipelines.len() == before && id != "*" {
                return Err(IndexError::of(
                    ErrorKind::ResourceNotFoundException,
                    format!("pipeline [{id}] is missing"),
                ));
            }
            Ok(())
        })
    }

    /// Forgets the pipelines in memory, so the next use reads their file again (ADR 0022).
    pub fn reload(&self) {
        self.bodies.reload();
    }
}

#[cfg(test)]
mod tests;
