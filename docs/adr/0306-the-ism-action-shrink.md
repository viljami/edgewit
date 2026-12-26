# 0306. The ISM action `shrink`

Status: accepted. Spec §5 (Index State Management). Builds on ADR 0305 (actions through the node's API) and ADR 0151
(`_shrink`).

## Context

An index gets as many shards as its writes need. Once it takes no more writes, fewer shards are enough: each one costs memory and
open files, and every search asks all of them. The plugin's `shrink` moves all shards to one node, locks that node, and links
their files into a new index.

## Decision

- **The action asks the node's own `_shrink`,** which reads the documents over the cluster, so no shard moves first. The body,
  its errors and what a policy shows are the plugin's: 67 actions with its answers.
- **Three steps:** `attempt_move_shards_step` checks the index (green, a free name, replicas or `force_unsafe`, at most 2^31
  documents a shard) and stops its writes; `attempt_shrink_step` starts the copy as a task; `wait_for_shrink_step` asks for the
  task on later runs, moves the aliases when `switch_aliases` says so, and lets the index take writes again.
- **The number of shards is the plugin's:** the greatest divisor of the index's own that is at most `num_new_shards` or
  `percentage_of_source_shards`, or the least that keeps each shard below `max_shard_size`.
- **A failure takes back the write block,** and the next try starts from the first step. A node that stops during the copy forgets
  the task. The part of a copy has a read block (ADR 0151), by which the next run knows it and deletes it.

## Consequences

- The copy keeps its write block and the old index stays, as in OpenSearch. A policy for the old index can delete it in a later
  state.
- **Documented divergences.** There is no `wait_for_move_shards_step`, and `action_properties` names no node or lock. An index that
  has as few shards already completes the action; in 3.10.1 the action fails at its next step, because the plugin has kept no
  properties. Several indices shrink at once, where the plugin lets one index at a time have a node.
- Still refused: `search_only`, `stop_replication` and `convert_index_to_remote`.
