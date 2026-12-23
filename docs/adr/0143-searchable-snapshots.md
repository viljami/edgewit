# 0143. Searchable snapshots

Status: accepted. Spec §4 and §6. Builds on ADRs 0025, 0064 and 0142.

## Context

Old indices are searched rarely and still take disk on every node that holds them. In OpenSearch a restore with
`"storage_type": "remote_snapshot"` makes an index that is searched from the snapshot: nodes with the `warm` role read
the parts of its files a search needs and keep those in a cache of limited size.

An Edgewit snapshot holds documents in chunks shared between snapshots, not segment files, so it cannot be searched as
it is.

## Decision

- **The first such restore of a snapshot makes its segments.** The node asked indexes each shard's documents on its own
  disk, merges them into one segment and uploads that under `_searchable/<snapshot uuid>/<index>/`, with the keys and the
  manifest of ADR 0142. A later restore finds them there. Deleting the snapshot removes them.
- **An ordinary snapshot stays as it is:** no larger and no slower for those who never search one.
- **The index names its snapshot** in OpenSearch's settings `index.store.type` and `index.searchable_snapshot.*`, which only
  a restore sets. It has OpenSearch's block 13, "remote index is read-only": no writes, and of its settings only those
  that need no write to its shards.
- **A shard is a tantivy index over a directory that reads from the repository.** Files are read in parts of 8 MiB, each
  kept as a file in the node's cache and mapped into memory. Requests for the same part wait for one download.
- **The cache** is on the node's disk under `searchable/cache`, holds at most `node.search.cache.size`, drops the part read
  longest ago, and survives a restart. `_nodes/stats` shows it as `aggregate_file_cache`.
- **Only nodes with the `warm` role hold these shards, and only nodes with `data` hold the others**, as in OpenSearch. The
  `target_pool` decider explains it.
- **No copy holds data of its own.** A shard whose node is gone starts at once on another warm node, any replica may
  take over, and disk watermarks do not count.
- **A snapshot in use cannot be deleted:** OpenSearch's 409 `snapshot_in_use_deletion_exception`.
- **A cluster of mixed versions** refuses such a restore until every node knows these indices.

## Alternatives

- **Snapshots that hold segment files**, as OpenSearch's do: a new format, larger snapshots, as merged segments share
  nothing between two of them, and restored documents that a newer index format could not read.
- **Making the segments while taking each snapshot:** every snapshot would pay for what few are used for.
- **Making them on the warm nodes, a shard each:** faster for many shards, with more to go wrong between nodes. The
  segments are the same, so it can be added later.

## Consequences

- The first restore takes about as long as an ordinary one and needs free disk for one shard at a time on the node asked.
  The segments take room in the repository beside the snapshot.
- **Documented divergences:** a cluster without a warm node refuses the restore with a 400, where OpenSearch leaves the
  shards unassigned. `replication.type` is dropped from the restored settings. There is no limit on how much larger than
  the cache the snapshots may be (`cluster.filecache.remote_data_ratio`). The cache's `active_in_bytes` is always 0.
  `index.searchable_snapshot.index.id` is the index's name. A create body with `index.searchable_snapshot.*` alone is refused.
