//! The cluster layer of Edgewit (ADR 0022): the cluster state every node holds, how shards are allocated to data
//! nodes, and the Raft log (openraft) that replicates the state from the elected cluster manager. No HTTP server:
//! the `edgewit` crate serves the transport endpoints and calls [`rpc::handle`].

#![forbid(unsafe_code)]

pub mod client;
pub mod log_store;
pub mod network;
pub mod rpc;
pub mod state;
pub mod state_machine;
pub mod traffic;

use std::io::Cursor;

pub use openraft;

pub use state::{ClusterState, Command, Member, Metadata};

openraft::declare_raft_types!(
    /// The Raft types of Edgewit's cluster state: commands in, nothing out, nodes addressed by their transport address.
    pub TypeConfig:
        D = Command,
        R = Applied,
);

/// What applying a command answers: the cluster state version it produced.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Applied {
    pub version: u64,
}

/// The Raft instance of a node.
pub type Raft = openraft::Raft<TypeConfig, state_machine::StateMachine>;

/// A snapshot's bytes: the cluster state as JSON.
pub type SnapshotData = Cursor<Vec<u8>>;

/// The Raft node id of the node whose Edgewit node id is `node_id`: its 64-bit FNV-1a hash, never 0. Node ids are 20
/// random characters, so two nodes of one cluster never share one.
#[must_use]
pub fn raft_id(node_id: &str) -> u64 {
    let hash = node_id
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    hash.max(1)
}

#[cfg(test)]
mod tests;
