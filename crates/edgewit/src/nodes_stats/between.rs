//! What `_nodes/stats` shows of a node among others (ADR 0520): what it said to them and heard (`transport`), and the cluster
//! states that came to it and that it made as the manager (`discovery`). A node alone has nothing to count there.

use std::sync::Weak;

use serde_json::{Value, json};

use crate::{node::Node, serve};

/// `transport`.
pub(super) fn transport(node: &Node) -> Value {
    let traffic = &node.traffic;
    let (received, received_bytes) = traffic.received();
    let (sent, sent_bytes) = traffic.sent();
    json!({
        "server_open": serve::open_to_nodes(),
        "total_outbound_connections": traffic.opened(),
        "rx_count": received,
        "rx_size_in_bytes": received_bytes,
        "tx_count": sent,
        "tx_size_in_bytes": sent_bytes,
    })
}

/// `discovery`.
pub(super) fn discovery(node: &Node) -> Value {
    let (waiting, came, made) = match node.cluster.get().and_then(Weak::upgrade) {
        Some(cluster) => (
            cluster.states_waiting(),
            cluster.states_came(),
            cluster.tasks.updates.get(),
        ),
        None => Default::default(),
    };
    shown(waiting, came, made)
}

fn shown(
    (pending, committed): (u64, u64),
    (whole, changes): (u64, u64),
    (done, failed, millis): (u64, u64, u64),
) -> Value {
    json!({
        "cluster_state_queue": {
            "total": pending + committed,
            "pending": pending,
            "committed": committed,
        },
        "published_cluster_states": {
            "full_states": whole,
            // The log brings the changes in their order, so each of them fits the state before it.
            "incompatible_diffs": 0,
            "compatible_diffs": changes,
        },
        "cluster_state_stats": {
            "overall": {
                "update_count": done,
                "total_time_in_millis": millis,
                "failed_count": failed,
            },
        },
    })
}
