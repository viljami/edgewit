//! Giving up on a node that went silent (ADR 0127). A node whose process ended refuses connections at once, but one
//! whose network is gone says nothing, and a request to it hangs until its timeout, long after the cluster counted the
//! node as gone. So a request ends when the cluster state says that its node left, and a node that is itself cut off
//! from the cluster manager stops waiting for others: a primary for its replicas at once, any other request once the
//! node it was sent to does not answer a probe either.

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use edgewit_cluster::{
    client::Error,
    openraft::{self, ServerState, async_runtime::WatchReceiver},
};

use super::{Cluster, discovery::LIVENESS};

/// How often a node notes whether it hears from the cluster.
const TICK: Duration = Duration::from_millis(500);

/// How long a node that is cut off still waits for an answer: the other node may be cut off with it, and answer, or
/// refuse the connection.
const GRACE: Duration = Duration::from_millis(500);

/// How long a node that is cut off waits before it probes a node that answered once more.
const PROBE_AGAIN: Duration = Duration::from_secs(1);

/// When this node last knew it was part of the cluster.
#[derive(Debug)]
pub struct Contact(Mutex<Instant>);

impl Default for Contact {
    fn default() -> Self {
        Self(Mutex::new(Instant::now()))
    }
}

impl Contact {
    /// Notes that the cluster was heard from `ago`.
    fn heard(&self, ago: Duration) {
        let mut last = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = Instant::now().checked_sub(ago) {
            *last = at.max(*last);
        }
    }

    fn silence(&self) -> Duration {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .elapsed()
    }
}

/// Keeps `cluster`'s [`Contact`] until the process ends: the manager hears from a majority of the nodes that elect it,
/// any other node from the manager.
pub async fn watch(cluster: Arc<Cluster>) {
    use openraft::Instant as _;
    loop {
        let ago = {
            let metrics = cluster.raft.metrics();
            let metrics = metrics.borrow_watched();
            if metrics.state == ServerState::Leader {
                let voters = metrics.membership_config.voter_ids().count();
                let acked = metrics.last_quorum_acked.as_ref().map(|at| at.elapsed());
                // The only node that elects needs to hear from no one, and one just elected has heard from the others.
                Some(acked.filter(|_| voters > 1).unwrap_or_default())
            } else {
                metrics.last_leader_contact.as_ref().map(|at| at.elapsed())
            }
        };
        if let Some(ago) = ago {
            cluster.contact.heard(ago);
        }
        tokio::time::sleep(TICK).await;
    }
}

impl Cluster {
    /// `answer`, from the node `node`, unless the cluster counts the node as gone before it comes, or this node is cut
    /// off from the cluster manager and `node` does not answer a probe.
    ///
    /// # Errors
    ///
    /// Those of `answer`, and that the node left or is silent.
    pub async fn unless_gone<T>(
        &self,
        node: &str,
        answer: impl Future<Output = Result<T, Error>>,
    ) -> Result<T, Error> {
        let mut states = self.subscribe();
        let gone = async {
            // A node this state does not know as live yet may well answer.
            let known = states.wait_for(|state| state.live.contains(node)).await;
            let known = known.map(drop);
            if known.is_err()
                || states
                    .wait_for(|state| !state.live.contains(node))
                    .await
                    .is_err()
            {
                std::future::pending::<()>().await;
            }
        };
        tokio::select! {
            answer = answer => answer,
            () = gone => Err(format!("node [{node}] left the cluster before it answered").into()),
            () = self.silent(node) => {
                Err(format!("neither node [{node}] nor the cluster manager answers this node").into())
            }
        }
    }

    /// Waits until this node is cut off and `node` leaves a probe without an answer. A node at work on a long search
    /// answers one, so the search goes on while the cluster elects a manager.
    async fn silent(&self, node: &str) {
        loop {
            self.cut_off().await;
            let Some(member) = self.state().members.get(node).cloned() else {
                return;
            };
            if !self.answers_as(&member.transport, &member).await {
                // A node that refuses connections also refuses the request itself, which says more: it was not taken.
                tokio::time::sleep(GRACE).await;
                return;
            }
            tokio::time::sleep(PROBE_AGAIN).await;
        }
    }

    /// Waits until this node has not heard from the cluster manager for [`LIVENESS`].
    async fn cut_off(&self) {
        while self.contact.silence() < LIVENESS {
            tokio::time::sleep(LIVENESS.saturating_sub(self.contact.silence())).await;
        }
    }

    /// `answer`, unless this node is cut off from the cluster manager before it comes.
    ///
    /// # Errors
    ///
    /// Those of `answer`, and that this node is cut off.
    pub async fn unless_cut_off<T, E: From<String>>(
        &self,
        answer: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        let cut_off = async {
            tokio::time::sleep(GRACE).await;
            self.cut_off().await;
        };
        tokio::select! {
            answer = answer => answer,
            () = cut_off => Err("this node lost the cluster manager".to_owned().into()),
        }
    }
}
