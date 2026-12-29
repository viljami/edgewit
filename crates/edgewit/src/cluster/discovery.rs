//! Finding and forming the cluster (ADR 0022), as OpenSearch's discovery does: a node asks the seed hosts (and the
//! members it already knows) who they are and who the manager is, and joins through the manager. When no cluster
//! exists yet, the nodes named in `cluster.initial_cluster_manager_nodes` bootstrap it once they have all found each
//! other: the one with the lowest Raft id initializes Raft with all of them as voters, and they elect a manager.
//! The manager then admits each joining node (a voter when it is cluster-manager-eligible, a learner otherwise),
//! publishes the cluster uuid, and tracks which nodes are live.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};

use edgewit_cluster::openraft::{self, BasicNode, ChangeMembers, async_runtime::WatchReceiver};
use edgewit_cluster::{Command, Member};
use serde::{Deserialize, Serialize};

use super::Cluster;

/// How long a node may stay silent before the manager counts it as gone: OpenSearch's follower checks give up after
/// three failed one-second checks plus their timeouts.
pub(super) const LIVENESS: Duration = Duration::from_secs(5);
/// How often discovery and the manager's duties run.
const TICK: Duration = Duration::from_millis(500);
/// How long one discovery probe waits.
const PROBE: Duration = Duration::from_secs(2);

/// What a node says about itself when asked.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hello {
    pub cluster_name: String,
    pub member: Member,
    /// The transport address of the manager it follows, if any.
    pub leader: Option<String>,
    /// Whether it is part of a formed cluster.
    pub formed: bool,
}

/// A node's request to join.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Join {
    pub cluster_name: String,
    pub member: Member,
}

impl Cluster {
    /// This node's answer to a discovery probe.
    #[must_use]
    pub fn hello(&self) -> Hello {
        Hello {
            cluster_name: self.name.clone(),
            member: self.local.clone(),
            leader: self.leader().map(|(_, addr)| addr),
            formed: self.is_formed(),
        }
    }

    /// Whether Raft has a membership, so this node is part of a formed cluster.
    fn is_formed(&self) -> bool {
        self.raft
            .metrics()
            .borrow_watched()
            .membership_config
            .nodes()
            .next()
            .is_some()
    }

    /// Whether the node at `addr` answers as `member`'s Raft id. A join that moves a known node to a new address
    /// is a node that moved, or someone taking over its place: while the node still answers at its old address, it
    /// has not moved.
    pub(super) async fn answers_as(&self, addr: &str, member: &Member) -> bool {
        self.client
            .post_json::<_, Hello>(addr, "/_cluster_internal/hello", &(), PROBE)
            .await
            .is_ok_and(|hello| {
                hello.cluster_name == self.name && hello.member.raft_id == member.raft_id
            })
    }

    /// Admits `member` as the manager: Raft membership first (a learner, then a voter when it is
    /// cluster-manager-eligible), then the member in the cluster state.
    ///
    /// # Errors
    ///
    /// This node is not the manager, or the change cannot be committed, or `member` would move a node that still
    /// answers at its old address, or is in a zone that is out of service.
    pub async fn admit(&self, member: Member) -> Result<(), String> {
        let going = self.decommission.get();
        if let Some(out) = going.as_ref().filter(|out| out.cuts(&member.attributes)) {
            return Err(format!(
                "node [{}] has decommissioned attribute [{out}]",
                member.name
            ));
        }
        let membership = self
            .raft
            .metrics()
            .borrow_watched()
            .membership_config
            .clone();
        let known = membership.get_node(&member.raft_id);
        if let Some(node) = known
            && node.addr != member.transport
            && self.answers_as(&node.addr, &member).await
        {
            tracing::warn!(
                "refused a join that would move node [{}] to {}: it still answers at {}",
                member.name,
                member.transport,
                node.addr
            );
            return Err(format!(
                "node [{}] still answers at [{}]; a node moves only once it is gone from its old address",
                member.name, node.addr
            ));
        }
        if known.is_none_or(|node| node.addr != member.transport) {
            self.raft
                .add_learner(
                    member.raft_id,
                    BasicNode {
                        addr: member.transport.clone(),
                    },
                    true,
                )
                .await
                .map_err(|err| err.to_string())?;
        }
        let voter = membership.voter_ids().any(|id| id == member.raft_id);
        let excluded = self.state().voting_exclusions.contains(&member.id)
            || going.is_some_and(|going| going.covers(&member.attributes));
        if member.is_manager() && !voter && !excluded {
            self.raft
                .change_membership(
                    ChangeMembers::AddVoterIds(BTreeSet::from([member.raft_id])),
                    false,
                )
                .await
                .map_err(|err| err.to_string())?;
        }
        if self.state().members.get(&member.id) != Some(&member) {
            self.propose(Command::Join(member)).await?;
        }
        Ok(())
    }
}

/// Runs discovery and, while this node is the manager, the manager's duties, until the process ends.
pub async fn run(cluster: Arc<Cluster>) {
    let mut leading_since: Option<Instant> = None;
    loop {
        if cluster.is_leader() {
            let since = *leading_since.get_or_insert_with(Instant::now);
            if let Err(err) = lead(&cluster, since.elapsed() >= LIVENESS).await {
                tracing::debug!("cluster manager duties: {err}");
            }
        } else {
            leading_since = None;
            if let Err(err) = discover(&cluster).await {
                tracing::debug!("discovery: {err}");
            }
        }
        tokio::time::sleep(TICK).await;
    }
}

/// One round of discovery for a node that is not the manager.
async fn discover(cluster: &Cluster) -> Result<(), String> {
    let joined = cluster.state().members.get(&cluster.local.id) == Some(&cluster.local);
    if let Some((_, leader)) = cluster.leader() {
        return if joined {
            Ok(())
        } else {
            join(cluster, &leader).await
        };
    }
    let hellos = probe(cluster).await;
    if let Some(leader) = hellos.iter().find_map(|hello| hello.leader.clone()) {
        return join(cluster, &leader).await;
    }
    if !cluster.is_formed() {
        bootstrap(cluster, &hellos).await?;
    }
    Ok(())
}

/// Asks the seed hosts and every known member who they are, and keeps the answers from this cluster.
async fn probe(cluster: &Cluster) -> Vec<Hello> {
    let mut addrs: BTreeSet<String> = cluster.seed_hosts.iter().cloned().collect();
    addrs.extend(
        cluster
            .state()
            .members
            .values()
            .map(|member| member.transport.clone()),
    );
    addrs.remove(&cluster.local.transport);
    let asks = addrs.iter().map(|addr| async move {
        cluster
            .client
            .post_json::<_, Hello>(addr, "/_cluster_internal/hello", &(), PROBE)
            .await
            .ok()
    });
    futures_util::future::join_all(asks)
        .await
        .into_iter()
        .flatten()
        .filter(|hello| hello.cluster_name == cluster.name && hello.member.id != cluster.local.id)
        .collect()
}

/// Bootstraps a new cluster once every initial cluster manager has been found; only the one with the lowest Raft id
/// initializes Raft, so the cluster forms once.
async fn bootstrap(cluster: &Cluster, hellos: &[Hello]) -> Result<(), String> {
    let wanted = &cluster.initial_managers;
    if !wanted.contains(&cluster.local.name) || !cluster.local.is_manager() {
        return Ok(());
    }
    let mut found: BTreeMap<&str, &Member> =
        BTreeMap::from([(cluster.local.name.as_str(), &cluster.local)]);
    for hello in hellos
        .iter()
        .filter(|hello| !hello.formed && hello.member.is_manager())
    {
        found.insert(hello.member.name.as_str(), &hello.member);
    }
    if !wanted.iter().all(|name| found.contains_key(name.as_str())) {
        return Ok(());
    }
    let voters: BTreeMap<u64, BasicNode> = wanted
        .iter()
        .filter_map(|name| found.get(name.as_str()))
        .map(|member| {
            (
                member.raft_id,
                BasicNode {
                    addr: member.transport.clone(),
                },
            )
        })
        .collect();
    if voters.keys().next() != Some(&cluster.local.raft_id) {
        return Ok(());
    }
    tracing::info!(
        "bootstrapping cluster [{}] with cluster managers {wanted:?}",
        cluster.name
    );
    cluster
        .raft
        .initialize(voters)
        .await
        .map_err(|err| err.to_string())
}

/// Asks the manager at `leader` to admit this node, and gives up once `leader` goes silent: another node may name a
/// manager that is already gone, and this node may be elected in its place meanwhile (issue 530).
async fn join(cluster: &Cluster, leader: &str) -> Result<(), String> {
    let request = Join {
        cluster_name: cluster.name.clone(),
        member: cluster.local.clone(),
    };
    let admitted = cluster.client.post_json::<_, ()>(
        leader,
        "/_cluster_internal/join",
        &request,
        Duration::from_secs(30),
    );
    tokio::select! {
        admitted = admitted => admitted.map_err(|err| err.to_string())?,
        () = silent(cluster, leader) => {
            return Err(format!("the cluster manager at [{leader}] went silent"));
        }
    }
    tracing::info!("joined cluster [{}] through {leader}", cluster.name);
    Ok(())
}

/// Waits until the node at `addr` leaves a probe without an answer.
async fn silent(cluster: &Cluster, addr: &str) {
    while cluster
        .client
        .post_json::<_, Hello>(addr, "/_cluster_internal/hello", &(), PROBE)
        .await
        .is_ok()
    {
        tokio::time::sleep(PROBE).await;
    }
}

/// The manager's duties: the cluster uuid, its own membership, and the live nodes once it has led long enough to
/// have heard from every live node.
async fn lead(cluster: &Cluster, settled: bool) -> Result<(), String> {
    let state = cluster.state();
    if state.cluster_uuid.is_empty() {
        let uuid = edgewit_core::id::generate().map_err(|err| err.to_string())?;
        cluster
            .propose(Command::Bootstrap { cluster_uuid: uuid })
            .await?;
    }
    if state.members.get(&cluster.local.id) != Some(&cluster.local) {
        cluster.admit(cluster.local.clone()).await?;
    }
    if !settled {
        return Ok(());
    }
    let live = live(cluster);
    let state = cluster.state();
    let clocked = clocked(&state);
    let now = now_ms();
    if live != state.live {
        let command = if clocked {
            Command::LiveAt { live, at: now }
        } else {
            Command::Live(live)
        };
        cluster.propose(command).await?;
    } else if clocked && state.next_expiry().is_some_and(|expiry| expiry <= now) {
        cluster.propose(Command::Tick(now)).await?;
    }
    Ok(())
}

/// Whether every member runs a version that applies [`Command::LiveAt`] and [`Command::Tick`] (ADR 0051): 3.13.0,
/// since 3.12.0 also names an earlier build without them. An older node could not read them, so the manager keeps
/// proposing [`Command::Live`] until all are upgraded.
fn clocked(state: &edgewit_cluster::ClusterState) -> bool {
    super::disk::runs_since(state, (3, 13))
}

/// This manager's clock: milliseconds since the Unix epoch.
pub(super) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// The members this manager heard from within [`LIVENESS`], itself included, by node id. Those of a zone that is out of
/// service (ADR 0212) and those whose disk fails (ADR 0478) are left out.
fn live(cluster: &Cluster) -> BTreeSet<String> {
    use openraft::Instant as _;
    let heard: BTreeSet<u64> = cluster
        .raft
        .metrics()
        .borrow_watched()
        .heartbeat
        .as_ref()
        .map(|acks| {
            acks.iter()
                .filter(|(_, ack)| ack.as_ref().is_some_and(|at| at.elapsed() < LIVENESS))
                .map(|(id, _)| *id)
                .collect()
        })
        .unwrap_or_default();
    let out = cluster.decommission.get();
    cluster
        .state()
        .members
        .values()
        .filter(|member| out.as_ref().is_none_or(|out| !out.cuts(&member.attributes)))
        .filter(|member| member.id == cluster.local.id || heard.contains(&member.raft_id))
        .filter(|member| !cluster.unwell.names(&member.id))
        .map(|member| member.id.clone())
        .collect()
}
