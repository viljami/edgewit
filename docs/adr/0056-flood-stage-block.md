# 0056. The flood stage watermark blocks writes to indices on a full disk

Status: accepted. Spec §4 (index settings) and §5 (cluster mode). Builds on ADR 0054 (disk watermarks) and ADR 0055
(moves off full disks). Part 3, the last, of milestone C7 ("disk-aware allocation") of the clustering plan.

## Context

Moving copies away (ADR 0055) takes time, and a disk can fill faster. OpenSearch's last defence is the flood stage
watermark (`cluster.routing.allocation.disk.watermark.flood_stage`, default 95%): every index with a shard copy on
such a node gets `index.blocks.read_only_allow_delete`, which refuses writes but lets clients delete to free space,
and the block is released automatically once all its nodes are below the high watermark. Edgewit had no index
blocks at all.

## Decision

- **The index setting.** `index.blocks.read_only_allow_delete` is a dynamic index setting (`true`/`false`, `null`
  resets), shown under `settings.index.blocks` like OpenSearch's. While it is `true`, document writes (index,
  create, update, bulk index/create/update items, `_update_by_query`, `_reindex` into the index) fail with
  OpenSearch's `cluster_block_exception`, status 429, reason `index [x] blocked by: [TOO_MANY_REQUESTS/12/disk
  usage exceeded flood-stage watermark, index has read-only-allow-delete block];`. Deletes (documents, bulk delete
  items, `_delete_by_query`, the index itself) go on. The check runs where the write is decided, on the primary's
  node, so a cluster needs nothing more.
- **The manager sets and releases it.** After each disk measurement (ADR 0054) the manager blocks each index with
  a copy on a node past the flood stage, and releases each blocked index whose copies are all on measured nodes
  below the high watermark, through the same metadata path as `PUT /{index}/_settings`. A block set by hand is
  released the same way, as OpenSearch's auto-release does. With the watermarks off or one data node, nothing is
  set or released.
- **Version gate.** A 3.16 primary would not refuse writes, so the manager sets blocks only once every member runs
  3.17.0 or later.

## Consequences

- A cluster stops writes to the indices that would fill a disk, keeps serving searches and deletes, and resumes
  writes by itself once space is back.
- **Divergences:** the block refuses document writes only; mapping and settings changes (OpenSearch's
  `METADATA_WRITE` level) are not refused. There is no `index.blocks.write`, `read_only` or `read` yet, and
  `_cluster/state` does not list the block under `blocks`. A single node never blocks itself, as OpenSearch does
  with `enable_for_single_data_node: false`.
