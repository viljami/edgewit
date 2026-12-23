# 0024. Balancing copies over the nodes, searches on replicas, and write consistency

Status: accepted. Spec §5 (cluster mode). Builds on ADR 0023 and closes three of its documented divergences.

## Context

ADR 0023 left a cluster that kept its copies where it first put them, read only primaries, and answered every write
as if the primary were the only copy. A node that joined later got only copies of new indices or rebuilt replicas, so
a cluster grown from three to four nodes stayed uneven; replicas served only failover; and `_shards.successful` and
`wait_for_active_shards` did not tell a client how many copies held its write (the parameter was refused with 400).
OpenSearch does all three: its balanced allocator moves copies onto a new node, searches spread over every active
copy (adaptive replica selection, or round robin without it), and writes report and wait for copies.

One part of the request that led here was not a divergence: in OpenSearch too a write waits for every in-sync replica
before it is acknowledged, and `wait_for_active_shards` only checks, before the write, that enough copies are active.

## Decision

- **Rebalancing.** The allocation stays deterministic and runs when a Raft entry is applied. Once every shard has its
  primary and all its replicas in sync and nothing is moving, a live data node holding at least two copies more than
  the one with the fewest moves one copy to it: a replica when such a node holds one that the target does not, else
  a primary. One move runs in the whole cluster at a time (OpenSearch allows two by default), so a node that joins
  is filled shard by shard while the cluster stays green.
- **How a copy moves.** The move is recorded on the shard (`Copies::moving`, `from` and `to`), and the target joins
  the shard's replicas without counting toward `number_of_replicas`. The primary copies the whole shard to it as it
  does for a new replica (ADR 0023), and writes reach it from then on. When the primary proposes it in sync, the
  allocation ends the move: a moved replica takes the old one's place; a moved primary is handed over, the primary
  term grows by one, and the shard's other replicas are taken out of sync, so they are copied again from the new
  primary and none keeps a write the old primary applied but never acknowledged. A move whose source or target leaves
  is dropped; its target stays as an ordinary replica when one is wanted. The old node drops its copy once it applies
  the state that no longer lists it.
- **Health and `_cat`.** A moving copy counts as `relocating_shards`, not as initializing, so the cluster stays
  green while it moves; `_cat/shards` lists it once, on its old node, as `RELOCATING` with `old -> ip id name`, and
  `_cat/health` fills `relo`. `GET /_cluster/health?wait_for_no_relocating_shards=true` waits until nothing moves.
- **Searches read replicas.** For each searched shard the coordinating node picks one copy among the live primary
  and in-sync replicas, each search starting at the next copy in turn, and asks each node for the shards it picked
  there; a node searches its replica as it would its primary. `preference` chooses as in OpenSearch: `_primary`,
  `_primary_first`, `_replica`, `_replica_first`, `_local`, `_only_local`, `_only_nodes:`, `_prefer_nodes:`, a
  custom string (the same copy each time while the copies stay the same), and any of them after `_shards:…|`. An
  unknown `_` preference is OpenSearch's 400. A shard no copy can serve is reported in `_shards.failed`. Searches
  that need one node (collapse, `top_hits`, rollup indices) still read primaries.
- **Refreshes reach replicas.** A write with `?refresh=true` or `wait_for` refreshes its primary and then asks each
  live replica to refresh, so a search on any copy sees it; `_refresh` refreshes every copy each node holds. Other
  refreshes stay per copy, by `refresh_interval`, as in OpenSearch.
- **Writes report their copies.** `_shards.successful` in write and `_bulk` answers is the primary plus the replicas
  that applied the write. `wait_for_active_shards` (`all`, a number, or `index-setting` for the default of 1) is
  accepted on index, create, update, delete and `_bulk`: the write waits up to its `timeout` (one minute by default)
  for that many active copies (the primary and in-sync replicas on live nodes), then fails with OpenSearch's 503
  `unavailable_shards_exception` (per item in `_bulk`). A negative or non-numeric value is OpenSearch's 400.
- **A write waits for its primary.** While the shard has no active primary, as during a failover or right after its
  index was made, a write on one document or an item of a `_bulk` waits for one up to `timeout` (default `1m`, `0` and
  `-1` do not wait), and is sent again when the primary moved. Then it answers OpenSearch's 503: `[logs][0] primary
  shard is not active Timeout: [1m]`. Nothing was written until then, so sending it again is safe. A read of one
  document does not wait.
- **Transport TLS** keeps hyper-rustls: it is the adapter between hyper and rustls, on the same rustls with ring as the
  HTTP API, with no other TLS library.

## Consequences

- A cluster grown by one data node ends up with copies within one of each other per node, without downtime, and
  each move costs one shard copy over the network (a moved primary also recopies its other replicas).
- Searches spread their load over every copy; two searches in a row may read different copies, which may differ by
  what each has refreshed, as in OpenSearch (a custom `preference` keeps one client on the same copies).
- **Documented divergences:** copies are balanced by count only (no shard size, disk watermarks or awareness
  attributes) and `cluster.routing.rebalance.enable` and `cluster.routing.allocation.*` are kept but not applied (they are since
  ADR 0054, 0057, 0058 and 0133); no
  adaptive replica selection (round robin); `_primary_term` in write answers is 1; `_stats` `total` equals
  `primaries`. The divergences ADR 0022 and 0023 list otherwise hold.
