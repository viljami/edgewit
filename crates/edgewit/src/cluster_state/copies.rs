//! The shard copies and nodes of the cluster state, for every API that shows where the shards are.

use edgewit_cluster::state::{ClusterState, Kind, ShardState};
use edgewit_core::catalog::IndexMeta;
use serde_json::{Map, Value, json};

use crate::node::Node;

/// Every copy of each shard of `meta`: where the cluster's `state` places them, else as `node` alone holds them.
pub(crate) fn of(meta: &IndexMeta, node: &str, state: Option<&ClusterState>) -> Vec<Copy> {
    match state {
        Some(state) => cluster_copies(meta, state),
        None => local_copies(meta, node),
    }
}

/// One shard copy as the routing table shows it.
pub(crate) struct Copy {
    pub index: String,
    uuid: String,
    pub shard: u32,
    pub kind: Kind,
    /// The id of the node holding it; none while unassigned.
    pub node: Option<String>,
    pub initializing: bool,
    /// Unassigned while the node that left with it is waited for (ADR 0051).
    delayed: bool,
}

impl Copy {
    /// The id OpenSearch gives each copy it allocates; here the same for the same copy on the same `node`.
    pub fn allocation_id(&self, node: &str) -> String {
        format!("{}-{}-{node}", self.uuid, self.shard)
    }

    pub fn render(&self) -> Value {
        let state = match (&self.node, self.initializing) {
            (None, _) => "UNASSIGNED",
            (Some(_), true) => "INITIALIZING",
            (Some(_), false) => "STARTED",
        };
        let mut out = json!({
            "state": state,
            "primary": self.kind == Kind::Primary,
            "searchOnly": self.kind == Kind::Search,
            "node": self.node,
            "relocating_node": null,
            "shard": self.shard,
            "index": self.index,
        });
        if let Some(node) = &self.node {
            out["allocation_id"] = json!({ "id": self.allocation_id(node) });
            return out;
        }
        let source = match self.kind {
            Kind::Search => "EMPTY_STORE",
            Kind::Primary | Kind::Replica => "PEER",
        };
        out["recovery_source"] = json!({ "type": source });
        out["unassigned_info"] = json!({
            "reason": if self.delayed { "NODE_LEFT" } else { "INDEX_CREATED" },
            "delayed": self.delayed,
            "allocation_status": "no_attempt",
        });
        out
    }
}

/// The copies of every shard of `meta`: the primary on this node, the others unassigned, as one node holds them.
fn local_copies(meta: &IndexMeta, node: &str) -> Vec<Copy> {
    let mut copies = Vec::new();
    for shard in 0..meta.settings.number_of_shards {
        copies.push(copy(
            meta,
            shard,
            Kind::Primary,
            Some(node.to_owned()),
            false,
        ));
        for _ in 0..meta.settings.number_of_replicas {
            copies.push(copy(meta, shard, Kind::Replica, None, false));
        }
        for _ in 0..meta.settings.number_of_search_replicas() {
            copies.push(copy(meta, shard, Kind::Search, None, false));
        }
    }
    copies
}

/// The copies of every shard of `meta` where the cluster state places them.
fn cluster_copies(meta: &IndexMeta, state: &ClusterState) -> Vec<Copy> {
    let mut copies = Vec::new();
    for shard in 0..meta.settings.number_of_shards {
        for listed in state.listed(&meta.uuid, shard) {
            let (node, initializing) = match listed.state {
                ShardState::Started(member) => (Some(member.id.clone()), false),
                ShardState::Initializing(member) => (Some(member.id.clone()), true),
                ShardState::Unassigned => (None, false),
            };
            // An allocated replica is unassigned only while its node is away and waited for (ADR 0051).
            let delayed = listed.allocated && listed.kind == Kind::Replica && node.is_none();
            copies.push(Copy {
                delayed,
                ..copy(meta, shard, listed.kind, node, initializing)
            });
        }
    }
    copies
}

fn copy(
    meta: &IndexMeta,
    shard: u32,
    kind: Kind,
    node: Option<String>,
    initializing: bool,
) -> Copy {
    Copy {
        index: meta.name.clone(),
        uuid: meta.uuid.clone(),
        shard,
        kind,
        node,
        initializing,
        delayed: false,
    }
}

/// The nodes: this one alone, else every live member of the cluster.
pub(crate) fn nodes(node: &Node, state: Option<&ClusterState>) -> Value {
    let Some(state) = state else {
        let address = format!("{}:9300", node.publish_address().ip());
        return json!({ node.id.clone(): {
            "name": node.name,
            "ephemeral_id": node.id,
            "transport_address": address,
            "attributes": node.attributes,
        }});
    };
    state
        .members
        .values()
        .filter(|member| state.live.contains(&member.id))
        .map(|member| {
            let entry = json!({
                "name": member.name,
                "ephemeral_id": member.id,
                "transport_address": member.transport,
                "attributes": member.attributes,
            });
            (member.id.clone(), entry)
        })
        .collect::<Map<_, _>>()
        .into()
}
