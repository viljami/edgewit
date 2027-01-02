# 0517: Index tiers, `_tier`

- Date: 2027-01-02
- Extends: [ADR 0142](0142-remote-backed-storage.md) and [ADR 0143](0143-searchable-snapshots.md)

## Context

OpenSearch 3.10 moves a remote-backed index between the nodes with the `data` role, the hot ones, and those with `warm`: `POST /{index}/_tier/warm` and `/hot`, `POST /_tier/_cancel/{index}`, `GET /{index}/_tier` and `GET /_tier/all`.
The requests are experimental there. Without the flag `opensearch.experimental.feature.writable_warm_index.enabled` nobody answers them.

OpenSearch 3.10.1 was asked with the flag, in a cluster of two hot nodes and a warm one whose indices were kept in `fs` repositories. Its validator was read for the refusals that such a cluster does not show.

## Decision

- **A tier is a kind of node an index belongs on.** The cluster state has it for each index (`IndexShards::tier`), and `IndexShards::fits` then says which nodes may hold it. The moves themselves are those that empty a full disk (ADR 0055), with the same limits of copies at once (ADR 0482).
  Writes and searches go on.
- **The primary moves first.** Until it is there, no replica is made or moved, because one could take its place on a small tier. An in-sync replica on a node that is hot and warm takes over at once.
- **Then the replicas elsewhere are dropped,** and start again beside the primary. Every acknowledged write is in the repositories of the index, so nothing depends on them. With one warm node the replica stays unassigned, the index is yellow and the move is done.
  OpenSearch 3.10.1 waits forever then.
- **`index.tiering.state` is the whole state:** `HOT_TO_WARM`, `WARM`, `WARM_TO_HOT` and `HOT`, beside when the move started. It is in the catalog, which every node has, so a new cluster manager carries on. The manager looks once a second whether nothing is left to move.
  `index.warm` and `index.composite_store.type` are shown as OpenSearch shows them. No client sets any of them, and a restored, cloned, split or shrunk index starts hot.
- **Cancelling is moving back.** The state is the old tier at once, a copy on its way is dropped, and those that had arrived return.
- **The refusals are OpenSearch's,** in its order: no warm node, not remote-backed, on another tier, red, too many at once (429, `cluster.tiering.max_concurrent_hot_to_warm_requests` 200 and `cluster.tiering.max_concurrent_warm_to_hot_requests` 10), and no room below the low watermark.
  The index gets one replica, as there, unless `auto_expand_replicas` counts them.
- **No flag.** An index moves only when someone asks.
- A node that is hot and warm belongs to both tiers. A single node with both roles has nothing to move: the state changes at once.
- While an older node is a member, a move is refused: it would allocate the index differently.

## Documented divergences

- **A warm copy is a whole copy on the node's disk.** OpenSearch keeps the files in the repository and reads parts of them through a cache, so that a warm node can hold more than its disk. Here the disk watermarks count for it, and a warm node needs room for what it gets.
  For more than fits, search a snapshot (ADR 0143).
- A node with `warm` and `data` is a hot node too. In OpenSearch it is only warm.
- The room is not checked while the disk of a new node is not measured yet. OpenSearch refuses until it is.
- The limits on memory (`cluster.tiering.jvm_usage_threshold_percent`) and on the file cache, and the check that one node has room for the largest shard, are not there.
- An index that waits for a node to come back shows its copies as `pending`.

## Consequences

Old indices can live on cheaper machines with large disks and stay writable. All 774 requests of OpenSearch's specification have an answer.
