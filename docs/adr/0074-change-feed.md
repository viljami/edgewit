# 0074. A change feed: `GET /_edgewit/{index}/_changes`

Status: accepted. Spec §5 (Edgewit-only endpoints). Builds on ADR 0052 (each shard keeps its deletes) and ADR 0040
(document- and field-level security). Milestone 1 of the change feed plan below; milestone 4 is ADR 0088, milestones 2, 3
and 5 are ADR 0171.

## Context

Systems next to Edgewit (a cache, a second store, a sync job to the cloud, a device that mirrors a few indices) want
to follow an index: read everything once, then only what changed, deletes included, without polling a search over a
timestamp field that misses deletes and late writes.

OpenSearch has no REST API for this. Its cross-cluster replication reads shard operations from `_seq_no` checkpoints
over the transport protocol, and Elasticsearch's `shard_changes` is internal too. So this is an Edgewit-only
endpoint, under `/_edgewit/` (spec §5), and Edgewit defines its shape.

Edgewit already holds what a feed needs. Each document is stored with the `_seq_no` of its last write, and since ADR
0052 each shard keeps its last 10,000 deletes with their `_seq_no` in `history.json`, to catch up replicas.
`_seq_no` counts per shard, so a position in an index is one `_seq_no` per shard.

## Decision

- **`GET /_edgewit/{index}/_changes?since=<cursor>&size=<n>&_source=<bool>`** answers the operations of one index
  (or an alias of exactly one index; alias filters do not apply, as for `GET /{index}/_doc/{id}`) from `since` on:
  each document whose last write has a `_seq_no` at or after its shard's position, and each delete since, with
  `_shard`, `_seq_no`, `_id`, `_version`, `op` (`index` or `delete`) and, for `index`, `_source` (left out with
  `_source=false`). They come in `(_seq_no, _shard)` order, at most `size` (default 1000, at most 10,000).
  A page of large documents ends early, after about 64 MiB of them: 3,000 documents of 200 KB took 2.9 GB at once.
- **The latest state, not every write.** A document written or deleted three times since `since` appears once, at its
  last `_seq_no`, so what is read twice holds nothing older the second time. A follower that applies the changes in order ends with the index's documents, which is what a feed is
  for; it does not see intermediate versions. Expiry by `index.data.retention` (ADR 0012) takes no `_seq_no` and is
  not in the feed: followers apply their own retention.
- **What a search sees.** The feed reads the shard as the last refresh left it (spec §3 D6), so a change appears
  once it is searchable, and `next` never passes a write that is not visible yet. `?refresh` is not needed: a
  follower reads again.
- **The cursor.** `since` is a comma list with one entry per shard, in shard order; it may be left out, meaning 0
  everywhere. For a one-shard index it is a single `_seq_no`, so a follower can start from any `_seq_no` it knows.
  The answer's `next` is the cursor to send next. When the answer holds everything a shard had, the shard's entry is
  its next visible `_seq_no`. When `size` cut a shard short, its entry is `<seq_no>~<horizon>`: the `_seq_no` after
  the last change sent, and the lowest visible `_seq_no` of the reads since the follower was last caught up. Clients
  treat `next` as opaque; a hand-written `since` uses plain numbers.
- **Expired positions are refused, exactly.** A follower that holds a document needs each later delete of it. A
  shard's deletes below its oldest kept one are forgotten, so a read whose entry `s` (and horizon `h`) needs deletes
  that are gone gets **410 `changes_expired_exception`**, naming the shard and telling the follower to start again
  from 0. The deletes a follower needs are those at or after `max(s, h)`, where a plain entry has `h = s` and a plain
  `0` holds nothing (no deletes needed). So a fresh read from 0 always works, a paged first read survives up to
  10,000 deletes between its pages, and a follower that keeps up is refused only after more than 10,000 deletes on
  one shard since its last read.
- **Positions past the shard** (`s` beyond the shard's next `_seq_no`: another index of the same name, or a typo)
  get 400 `illegal_argument_exception`. A position past the visible `_seq_no` but within the shard (writes not yet
  refreshed) answers no change for that shard and keeps its entry.
- **Permissions.** The endpoint is the index action `indices:data/read/changes`, so OpenSearch's `read` action
  group and `indices:data/read/*` grant it. Document- and field-level security cannot apply to it yet, so a user
  whose roles restrict the index is refused with 403, as for every read action ADR 0040 does not apply.
- **Cluster mode is milestone 4.** Until then the node answers from its own copies and a shard whose primary is
  elsewhere is 503 `unavailable_shards_exception`.

## Milestones

Each one is usable on its own.

1. **The feed on one node** (this ADR): cursor, deletes, paging, exact expiry, security.
2. **Cheap polls.** `_seq_no` becomes an indexed fast column, so a read finds the documents after a position
   without reading every stored document of the shard; indices written before it keep the scan.
3. **Long polling.** `wait_for_changes=true&timeout=30s` holds the read until a change after `since` is visible or
   the timeout passes, so followers get changes within a refresh without polling.
4. **Cluster mode.** Any node answers: each shard is read from its primary, and the cursor carries each shard's
   primary term, so a follower re-reads from a safe position after a failover.
5. **Document- and field-level security** applied to the feed, once the security plan settles how a delete of a
   document the user may not see is shown.

## Consequences

- A follower needs no timestamp field, sees deletes, and can restart from the last `next` it stored.
- The first milestone reads every stored document of each shard per call (like the replica catch-up of ADR 0052),
  and the shard's writes wait while it does, so frequent polls of large shards cost CPU and write latency until
  milestone 2.
- The 10,000 kept deletes per shard bound how far a follower may fall behind; it learns that from a 410, never from
  silently missing a delete.
