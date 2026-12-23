# 0086. Cross-cluster search

Status: accepted. Spec §3 (`_search` with `alias:index`). Builds on ADR 0085 (remote clusters) and ADR 0022 (the
cluster search). Milestone C12 ("cross-cluster search") of the clustering plan, part 2.
`filters` runs in the aggregation engine since ADR 0149, on every node.

## Context

With remote clusters named (ADR 0085), OpenSearch searches `alias:index` on the remote cluster `alias`; the alias may
be a pattern (`edge-*:logs-*`), and a search may mix local and remote parts. The answer names remote hits
`alias:index` and adds `_clusters` (`total`, `successful`, `skipped`). A remote that does not answer fails the search
unless its `skip_unavailable` is set, when it is counted as skipped. OpenSearch either lets each cluster reduce its own
part (`ccs_minimize_roundtrips=true`, its default) or reduces every shard's result on the coordinating node (`false`).

## Decision

- **Shard partials, reduced once.** The coordinating node gathers its own shards' query phase as a cluster search
  does, and asks one node of each remote cluster, over the transport (`/_cluster_internal/remote_search`), for its
  shards' partials. Every partial is reduced together, so totals, sorts and aggregations (exact `terms` counts
  included) come out as if every index were local. This is OpenSearch's `ccs_minimize_roundtrips=false`: one round
  trip per remote cluster, since a remote node gathers its own cluster's shards.
- **Remote parts are named `alias:index`** in hits, `_shards.failures` and the index metadata the reduce reads.
- **The remote checks the user with its own roles.** With security on, the coordinating node passes the user's name
  and backend roles; the remote maps its own roles to them and checks `indices:data/read/search` on its part, as
  OpenSearch does. The coordinating node leaves `alias:index` parts out of its own check (no local name holds `:`).
  A remote with security on refuses a search that carries no user, and refuses every search until its security layer
  is loaded.
- **What is refused:** users whose roles restrict documents or fields (the remote cluster has its own roles),
  `collapse`, `top_hits` and the `filters` aggregation (which need every hit on one node, as in a cluster search),
  scroll and point in time.
- **Only in a cluster.** A single node has no transport client; a device that searches others runs as a cluster of
  one.

## Consequences

- One Dashboards on a central cluster searches every site's indices with `site-*:logs-*`.
- `_count`, `_msearch` and `ccs_minimize_roundtrips=true` come later; the parameter is not accepted yet.
- A remote's failure to answer is OpenSearch's `connect_transport_exception` (500).
