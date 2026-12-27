//! What the nodes of a cluster ask each other about their groups.

use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{Json, extract::State};
use edgewit_cluster::Member;
use edgewit_workload::permits::LEASE;
use serde::{Deserialize, Serialize};

use super::{state::lock, tally::Counts};
use crate::cluster::{Cluster, route::Context};

/// The transport endpoint.
pub(crate) const PATH: &str = "/_cluster_internal/workload";

/// How long a node may take to answer.
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum Ask {
    /// What the node counted.
    Counts,
    /// A place for a search among those that `limit` allows under `key`.
    Take { key: String, limit: u32 },
    /// The search still runs.
    Renew { key: String, number: u64 },
    /// The search is done.
    Give { key: String, number: u64 },
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum Answer {
    Counts(BTreeMap<String, Counts>),
    /// The number of the place, if there was one.
    Taken(Option<u64>),
    Noted,
}

/// Asks `member`.
///
/// # Errors
///
/// Why it did not answer.
pub(super) async fn ask(cluster: &Cluster, member: &Member, asked: &Ask) -> Result<Answer, String> {
    let sent = cluster
        .client
        .post_json(&member.transport, PATH, asked, TIMEOUT);
    let sent = cluster.unless_gone(&member.id, sent).await;
    sent.map_err(|err| err.to_string())
}

/// Answers another node.
pub(crate) async fn endpoint(
    State(context): State<Arc<Context>>,
    Json(asked): Json<Ask>,
) -> Json<Answer> {
    let workload = &context.node.workload;
    let now = Instant::now();
    Json(match asked {
        Ask::Counts => Answer::Counts(workload.counts()),
        Ask::Take { key, limit } => {
            Answer::Taken(lock(&workload.shared).take(&key, limit, now, Some(now + LEASE)))
        }
        Ask::Renew { key, number } => {
            lock(&workload.shared).renew(&key, number, now + LEASE);
            Answer::Noted
        }
        Ask::Give { key, number } => {
            lock(&workload.shared).give(&key, number);
            Answer::Noted
        }
    })
}
