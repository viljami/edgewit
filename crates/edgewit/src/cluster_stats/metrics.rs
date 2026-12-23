//! Which parts of `_cluster/stats` a request asks for.

use edgewit_core::error::IndexError;

use crate::nodes_stats::bracketed;

/// Every metric OpenSearch 3.10.1 knows here.
const METRICS: &[&str] = &[
    "os",
    "process",
    "jvm",
    "fs",
    "plugins",
    "ingest",
    "network_types",
    "discovery_types",
    "packaging_types",
    "indices",
];

/// The index metrics OpenSearch 3.10.1 knows under `indices`.
const INDEX_METRICS: &[&str] = &[
    "shards",
    "docs",
    "store",
    "fielddata",
    "query_cache",
    "completion",
    "segments",
    "mappings",
    "analysis",
];

/// The metrics and index metrics asked for.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Wanted {
    metrics: Vec<String>,
    index_metrics: Vec<String>,
}

impl Wanted {
    /// Those the comma lists `metrics` and `index_metrics` of the request to `path` name; every one without a list.
    ///
    /// # Errors
    ///
    /// OpenSearch's 400 for an unknown metric, `_all` beside others, or index metrics without `indices`.
    pub(super) fn parse(
        path: &str,
        metrics: Option<&str>,
        index_metrics: Option<&str>,
    ) -> Result<Self, IndexError> {
        let wanted = Self {
            metrics: selected(path, metrics, METRICS, "")?,
            index_metrics: selected(path, index_metrics, INDEX_METRICS, "index ")?,
        };
        match index_metrics {
            Some(list) if !wanted.metric("indices") => Err(IndexError::illegal_argument(format!(
                "request [{path}] contains index metrics [{list}] but indices stats not requested"
            ))),
            _ => Ok(wanted),
        }
    }

    pub(super) fn metric(&self, name: &str) -> bool {
        self.metrics.iter().any(|metric| metric == name)
    }

    pub(super) fn index_metric(&self, name: &str) -> bool {
        self.index_metrics.iter().any(|metric| metric == name)
    }

    /// Whether anything of the nodes is asked for.
    pub(super) fn of_nodes(&self) -> bool {
        self.metrics.iter().any(|metric| metric != "indices")
    }
}

fn selected(
    path: &str,
    list: Option<&str>,
    known: &[&str],
    kind: &str,
) -> Result<Vec<String>, IndexError> {
    let owned = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();
    let Some(list) = list else {
        return Ok(owned(known));
    };
    let names: Vec<&str> = list.split(',').collect();
    if names.contains(&"_all") {
        return if names.len() == 1 {
            Ok(owned(known))
        } else {
            Err(IndexError::illegal_argument(format!(
                "request [{path}] contains _all and individual {kind}metrics [{list}]"
            )))
        };
    }
    let mut unknown = names.clone();
    unknown.retain(|name| !known.contains(name));
    if unknown.is_empty() {
        return Ok(owned(&names));
    }
    let plural = if unknown.len() > 1 { "s" } else { "" };
    Err(IndexError::illegal_argument(format!(
        "request [{path}] contains unrecognized {kind}metric{plural}: {}",
        bracketed(unknown)
    )))
}

#[cfg(test)]
mod tests;
