//! The histories of alerts, findings and comments, which are rolled over as in OpenSearch (ADR 0463).

use axum::Router;
use edgewit_alerting::{
    alert, comment,
    documents::finding,
    limits::{self, Limits},
};
use edgewit_core::{engine::Engine, rolling::Rolling};
use serde_json::Value;

use crate::internal::{
    Failed,
    rolled::{Family, Looked, Since},
};

/// One of them, with what the settings say about it and what its indices are made of.
struct History {
    family: Family,
    rolling: fn(&Limits) -> &Rolling,
    definition: fn() -> Value,
}

pub const ALERTS: &str = ".opendistro-alerting-alert-history-write";
pub const FINDINGS: &str = ".opensearch-alerting-finding-history-write";
pub const COMMENTS: &str = ".opensearch-alerting-comments-history-write";

static ALL: [History; 3] = [
    History {
        family: Family {
            write: ALERTS,
            prefix: alert::HISTORY,
            since: Since::Next,
        },
        rolling: |limits| &limits.alerts,
        definition: alert::index,
    },
    History {
        family: Family {
            write: FINDINGS,
            prefix: finding::HISTORY,
            since: Since::Next,
        },
        rolling: |limits| &limits.findings,
        definition: finding::index,
    },
    History {
        family: Family {
            write: COMMENTS,
            prefix: comment::HISTORY,
            since: Since::Next,
        },
        rolling: |limits| &limits.comments,
        definition: comment::index,
    },
];

/// The one whose documents go to the alias `write`.
pub(super) fn of(write: &str) -> Option<&'static Family> {
    let mut families = ALL.iter().map(|history| &history.family);
    families.find(|family| family.write == write)
}

/// When each of them was last looked at.
#[derive(Debug, Default)]
pub struct Tidier([Looked; 3]);

impl Tidier {
    /// Rolls those over that are due at `now`, and deletes what they keep no longer.
    pub async fn tidy(&mut self, api: &Router, engine: &Engine, now: i64) {
        let limits = limits::get();
        for (history, looked) in ALL.iter().zip(&mut self.0) {
            let rolling = (history.rolling)(&limits);
            if !engine.is_recovered() || !looked.is_due(rolling, now) {
                continue;
            }
            let becomes = (rolling, (history.definition)());
            if let Err(Failed { reason, .. }) = history.family.tidy(api, engine, becomes, now).await
            {
                let write = history.family.write;
                tracing::warn!("alerting: {write} cannot be tidied: {reason}");
            }
        }
    }
}
