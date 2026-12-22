# 0090. Replication stats

Status: accepted. Spec §5 (`GET /_plugins/_replication/follower_stats`, `GET /_plugins/_replication/leader_stats`).
Milestone 3 of ADR 0087, part 2: with it, cross-cluster replication (milestone C13 of the clustering plan) is done.

## Context

Operators of a central cluster need to see how far each follower index is behind and whether reads or writes fail,
and the operators of a site need to see what its followers take from it. The replication plugin answers with
`follower_stats` and `leader_stats`, which tools and dashboards already read.

## Decision

- **Counted in memory, where the work happens.** The cluster manager replays every follower (ADR 0087), so it counts
  per follower index the changes read and written, the failed reads and writes and the time spent writing. A leader
  node counts per leader index the changes it served, their source bytes and the time spent reading. Like the
  plugin's metrics, the counts start from zero after a restart; the manager's follower counts also start from zero
  when another node becomes the manager.
- **`follower_stats`** is answered by the manager: `num_syncing_indices`, `num_bootstrapping_indices`,
  `num_paused_indices`, `num_failed_indices` (always 0: a failure pauses), `num_shard_tasks` (the syncing followers'
  shards), `num_index_tasks`, then the plugin's counters summed over the syncing followers and per follower in
  `index_stats` (`operations_written`, `operations_read`, `failed_read_requests`, `failed_write_requests`,
  `follower_checkpoint`, `leader_checkpoint`, `total_write_time_millis`; the throttled counts are 0, as nothing is
  throttled).
- **`leader_stats`** is answered by any node, which asks every live node for its counts over the transport
  (`/_cluster_internal/ccr/leader_stats`) and sums them: `num_replicated_indices`, then per leader index and summed
  `operations_read`, `operations_read_lucene` (the same: Edgewit reads changes from its indices), `bytes_read`,
  `total_read_time_lucene_millis`, and the translog counts as 0.
- **Security.** `follower_stats` needs `indices:admin/plugins/replication/follower/stats` and `leader_stats`
  `indices:admin/plugins/replication/index/stats`, the plugin's action names, checked as cluster permissions.

## Consequences

- Dashboards and scripts written for the plugin's stats work against Edgewit.
- A node that does not answer is left out of `leader_stats` rather than failing it.
- The counts are not persisted; a long-term view belongs in a metrics system scraping them.
