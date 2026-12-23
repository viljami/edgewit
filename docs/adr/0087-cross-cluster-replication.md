# 0087. Cross-cluster replication

Status: accepted. Spec §3 (`_plugins/_replication`). Builds on ADR 0085 (remote clusters), ADR 0074 (the change
feed) and ADR 0022 (cluster mode). Milestone C13 ("cross-cluster replication") of the clustering plan, part 1.

## Context

OpenSearch's cross-cluster replication plugin keeps a follower index on one cluster in step with a leader index on
a remote cluster. `PUT _plugins/_replication/{follower}/_start` with `leader_alias` and `leader_index` creates the
follower from the leader's settings and mappings, copies the leader's data (bootstrap) and then replays the leader's
operations (syncing); `_pause`, `_resume`, `_stop` and `_status` manage it. The follower carries the index setting
`index.plugins.replication.follower.leader_index` and the block `index read-only(cross-cluster-replication)` (403),
so only replication writes to it. The follower pulls; the leader's cluster only answers.

Edgewit has what this needs: remote clusters reached over the transport (ADR 0085), and a change feed (ADR 0074) that
answers every document written since a per-shard cursor and every delete since, with a cursor to continue from.

## Decision

- **The follower pulls the change feed over the transport.** A leader node answers two transport requests,
  `/_cluster_internal/ccr/index` (the leader index's metadata) and `/_cluster_internal/ccr/changes` (a page of the
  change feed from a cursor), as the user who started replication, checked with the leader's own roles
  (`indices:data/read/plugins/replication/changes` on the leader index, which `indices:data/read/*` grants), as in
  cross-cluster search (ADR 0086).
- **Bootstrap is the feed from 0.** Reading the feed from cursor 0 answers every document of the leader, so the
  follower needs no separate copy phase: it is `BOOTSTRAPPING` until it first catches up, then `SYNCING`. A cursor
  the leader no longer covers (410 `changes_expired_exception`, after more than 10,000 deletes on a leader shard since
  the follower's last read) makes the follower start over from 0, so it never misses a delete.
- **The cluster manager replays.** Once a second, while it is the manager, a node reads up to 10,000 changes per
  syncing follower and writes them to the follower with `_bulk` over the cluster (`index` with the leader's `_id`
  and `_source`, `delete` by `_id`), then stores the cursor. The followers, their state and cursors live in
  `replication.json`, published to the cluster like `sm.json`, so a new manager carries on from the last cursor it
  holds; replaying changes again is harmless, because each change is the latest state of its document. An
  unreachable leader is retried; any other leader error pauses the replication with `AutoPaused: <reason>`, as the
  plugin pauses on failures it cannot get past. Deleting the follower index ends its replication.
- **The follower is read-only.** It is created with the leader's mappings and settings (shards, replicas,
  `refresh_interval`) and `index.plugins.replication.follower.leader_index`, which users cannot set. While it has the
  setting, writes and deletes of its documents, by any API, are refused with OpenSearch's 403
  `cluster_block_exception` (`index [x] blocked by: [FORBIDDEN/1000/index read-only(cross-cluster-replication)];`).
  The replay's `_bulk` carries an internal header that only the cluster manager sets and every client request loses.
  `_stop` removes the setting, and the index becomes an ordinary index.
- **A silent leader holds up nothing else (7.9.1).** A leader may take 60 seconds not to answer. `_start` and the
  auto-follow rules ask it before they take the manager's metadata lock, and hold the lock only to create the follower
  and publish it, so other changes to indices, mappings and templates go on meanwhile.
- **The API and its errors are the plugin's.** `_start` (with `use_roles` checked, and `wait_for_restore` accepted
  while the answer comes at once, since the bootstrap runs under the manager that answers), `_pause` (with `reason`), `_resume`, `_stop` and `_status`, which answers `status`, `reason`,
  `leader_alias`, `leader_index`, `follower_index` and, while syncing, `syncing_details` (`leader_checkpoint`,
  `follower_checkpoint` and `seq_no`, summed over the shards). Errors are the plugin's messages: a follower index that
  exists, a missing leader index (`index_not_found_exception` for `alias:index`), a replicated leader, pausing a paused
  replication, resuming a running one, and anything on an index that is not replicating.
- **Only in a cluster.** The replication APIs need cluster mode, as remote clusters do; a single node answers 400.

## Milestones

1. **Follower indices** (this ADR): start, pause, resume, stop and status, with a leader whose primaries are all on
   the node that answers (a cluster of one, the common edge site).
2. **Leaders of any size**: the change feed in a cluster (ADR 0074's milestone 4), each shard read from its primary
   (done, ADR 0088).
3. **Auto-follow and stats**: `_plugins/_replication/_autofollow` rules that start a follower for each new leader
   index matching a pattern, and `leader_stats`, `follower_stats` and `autofollow_stats` (auto-follow and
   `autofollow_stats` done, ADR 0089; `leader_stats` and `follower_stats` done, ADR 0090).

## Consequences

- A central cluster keeps live, read-only copies of each site's indices, searchable with its own Dashboards, and a
  site that goes offline is caught up when it returns.
- The follower sees the leader's latest state, not every intermediate version, and its `_version` and `_seq_no`
  are its own. Mapping changes on the leader after the start reach the follower through dynamic mapping only.
- A leader shard that is not on the answering node fails the replication with a reason in `_status` until
  milestone 2.
