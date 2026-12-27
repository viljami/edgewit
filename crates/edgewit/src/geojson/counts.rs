//! What `_upload/stats` counts.

use std::{
    collections::VecDeque,
    sync::{Mutex, PoisonError},
};

use serde_json::{Value, json};

/// How many uploads are listed: the latest ones. OpenSearch lists all, until it has no memory left.
const LISTED: usize = 1000;

/// One upload whose documents were written, or refused one by one.
#[derive(Debug, Clone)]
pub(super) struct Upload {
    pub id: String,
    pub documents: u64,
    pub failed: u64,
    /// How long the writes took, in milliseconds.
    pub took: u64,
}

/// The uploads that a node answered since it began.
#[derive(Debug, Default)]
pub struct Counts(Mutex<Kept>);

#[derive(Debug, Default)]
struct Kept {
    requests: u64,
    documents: u64,
    failed: u64,
    took: u64,
    latest: VecDeque<Upload>,
}

impl Counts {
    fn kept<T>(&self, with: impl FnOnce(&mut Kept) -> T) -> T {
        with(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Counts a request, whatever comes of it.
    pub(super) fn asked(&self) {
        self.kept(|kept| kept.requests += 1);
    }

    pub(super) fn add(&self, upload: Upload) {
        self.kept(|kept| {
            kept.documents += upload.documents;
            kept.failed += upload.failed;
            kept.took += upload.took;
            if kept.latest.len() == LISTED {
                kept.latest.pop_front();
            }
            kept.latest.push_back(upload);
        });
    }

    /// The counts of the node `node`.
    pub(super) fn shown(&self, node: &str) -> Value {
        self.kept(|kept| {
            let metrics = kept.latest.iter().map(|upload| {
                json!({
                    "node_id": node, "id": upload.id, "type": "geojson", "upload": upload.documents,
                    "success": upload.documents - upload.failed, "failed": upload.failed, "duration": upload.took,
                })
            });
            json!({
                "total": {
                    "request_count": kept.requests, "upload": kept.documents,
                    "success": kept.documents - kept.failed, "failed": kept.failed, "duration": kept.took,
                },
                "metrics": metrics.collect::<Vec<_>>(),
            })
        })
    }
}

#[cfg(test)]
mod tests;
