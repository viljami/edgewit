# 0023. Replicas, cluster-wide jobs and APIs, voting exclusions and transport TLS

Status: accepted. Spec §5 (cluster mode), §6 (transport keys). Builds on ADR 0022 and closes the gaps it listed:
milestone C5 of the clustering plan (replicas), and the APIs and settings a cluster still refused.

## Context

ADR 0022 formed a cluster and spread primaries over the data nodes, with no replicas: a node that left took its
shards with it, and the cluster stayed red until it returned. ISM, rollups and `_mget` answered 400 in a cluster,
`_stats` and `_nodes/stats` reported only the answering node, a node could never leave the cluster for good, and the
transport was plain HTTP. OpenSearch does all of these, so a client or runbook written for it hit an Edgewit refusal.

## Decision

- **Replicas.** The allocation (still deterministic, run when a Raft entry is applied) holds, for each shard, its
  primary's node, a primary term, its replicas' nodes and which replicas are in sync. A missing copy goes to the live
  data node holding the fewest copies that holds no copy of that shard yet; two copies of a shard never share a node.
  When a primary's node is gone, the in-sync replica on the live node with the lowest id becomes primary and the term
  grows by one; without an in-sync replica the primary waits for its node (red), as before. A replica on a node that
  is gone is dropped, and a new one is allocated on another node when there is one.
- **Writes.** A primary applies a batch to its write-ahead log and index, then sends the batch's WAL records (each with
  its `_seq_no`, operation, id, version and source) to every replica before it acknowledges, under a per-shard lock
  so replicas apply records in `_seq_no` order. A replica applies records with the primary's `_seq_no`s and skips any
  it already holds. A send that fails to an in-sync replica marks the replica stale through the manager (a Raft
  entry) before the write is acknowledged, so a replica that missed an acknowledged write never takes over; if the
  manager cannot be reached, the write fails with 503. A write that reaches a replica of an older primary term is
  refused.
- **Recovery.** The primary's node copies a whole shard to each replica that is not in sync: under the shard's lock it
  commits, takes every document as a WAL record plus its next `_seq_no`, and sends them; the replica wipes its copy,
  restores them, and the primary proposes it in sync before releasing the lock, so no write slips between the copy
  and the claim. Copying documents, not segment files, keeps the replica's index Edgewit's own and needs no file
  format between nodes. A node that comes back with a copy of a shard whose primary moved elsewhere drops that copy and
  is copied again.
- **Searches** read the primaries; replicas exist for failover. A replica becomes searchable within its index's
  `refresh_interval`.
- **Metadata changes are acknowledged by every node.** After publishing, the manager waits until every live node has
  applied the new state (as OpenSearch's publication waits for acknowledgements), so a client's next request to any
  node, not only the one it wrote to, sees the change.
- **`_mget`** groups the documents by the node holding each one's shard and sends each node one `_mget`; the answers
  come back in the request's order.
- **ISM and rollups.** Their APIs change metadata, so they run on the manager, and `ism.json` and `rollups.json` are
  published with the catalog. The manager alone runs the jobs (rollups every second, ISM every `ism.job_interval_secs`)
  under the metadata lock, and publishes what they changed. A job that reaches past the manager's own shards goes
  through the cluster: index sizes and document counts (rollover and transition conditions) are gathered from the
  nodes holding the primaries, a rollup's source aggregations run as a cluster search, and its documents are written
  with a cluster `_bulk`. `_rollover` with conditions measures the whole index the same way.
- **`_stats`** runs on every data node over its primaries and the counts add up; **`_nodes/stats`** asks each node
  the request selects for its own entry (`_local`, names, ids and globs are resolved on the coordinating node).
- **Voting exclusions and leaving for good.** `POST /_cluster/voting_config_exclusions?node_names=|node_ids=` records
  the exclusions in the cluster state and removes those nodes from Raft's voters (they stay learners and members); at
  most 10, and never all voters. `DELETE /_cluster/voting_config_exclusions` waits (unless `wait_for_removal=false`)
  for the excluded nodes to leave, removes those that left from Raft and from the cluster state, makes any still here
  voters again, and clears the list. A node that left holding the only copy of a shard is not removed (503): its data
  would be lost.
- **Transport TLS.** With `transport.tls.cert_file`, `transport.tls.key_file` and `transport.tls.ca_file` (all three
  or none) the transport speaks HTTPS with mutual authentication: each node presents its certificate when serving and
  when calling, and accepts only certificates the configured authorities signed. A client checks the server's
  certificate against the address it dials, so a node's certificate names its transport host (an IP address SAN when
  nodes are addressed by IP). rustls with ring, as the HTTP API's TLS (ADR 0021).

## Consequences

- With one replica, a three-node cluster loses a data node without going red or losing an acknowledged write, and the
  replicas it held are rebuilt on the remaining nodes; when the node returns it is caught up.
- Replication is synchronous: a write waits for every replica, so a slow replica slows writes to its shards.
- **Documented divergences:** `_primary_term` in write answers and `_shards.successful` count the primary only;
  replicas are not searched, and `?refresh=true` refreshes the primary only; there is no rebalancing, so a node that
  joins gets only new copies; `_stats` `total` equals `primaries`; ISM and rollup jobs are paused while the cluster has
  no manager. The remaining ADR 0022 divergences hold: `dfs_query_then_fetch` sums term statistics per node, and a
  single node's data cannot be moved into a cluster.
