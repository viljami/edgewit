# 0019. One node with OpenSearch's cluster identity, and indices of several shards

Status: accepted. Spec §1 (non-goals), §4 (shards), §5 (node and cluster APIs, multi-get), §6 (cluster keys).

## Context

Edgewit answered every cluster question as a fixed one-shard, always-green node: `number_of_shards` other than 1 and
`number_of_replicas` above 1 were refused, `GET /` and `_cluster/health` reported a cluster named `edgewit`, and
`_cat/health`, `_cat/nodes`, `_cat/shards`, `_nodes` and `_cluster/settings` did not exist. Clients and deployment
files written for OpenSearch use all of these: Helm values and `docker-compose.yml` set `cluster.name`, `node.name`
and `discovery.type`; dashboards read `_nodes`; index templates ask for several shards and a replica. The clustering
plan (C1 and C2) also needs shard routing to be OpenSearch's before any shard can move between nodes.

## Decision

- **Identity.** `cluster.name`, `node.name`, `node.roles`, `node.attr.*`, `discovery.type`, `discovery.seed_hosts`
  and `cluster.initial_cluster_manager_nodes` are config keys under OpenSearch's names, also read from the variables
  the OpenSearch Docker image reads. A config that asks for more than one node fails fast. The cluster uuid and node
  id are generated on the first start and kept in `<data_dir>/node.json`. The router state carries the node
  (`edgewit::node::Node`) next to the engine.
- **Shards.** `index.number_of_shards` is 1 to 1024. Shard 0 keeps the index's directory
  (`<data_dir>/indices/<uuid>/`), so existing data needs no migration; shard `n` lives in `<uuid>/shards/<n>/`. Each
  shard is the existing `Shard`: its own WAL, `_seq_no` and tantivy index. `edgewit-core::routing` puts a document on
  OpenSearch's shard: murmur3 x86 32 of the `_id` as UTF-16LE, `floorMod` by `routing_num_shards`, divided by the
  routing factor, with `routing_num_shards` derived as OpenSearch 3 derives it. Bulk batches per shard.
- **Search.** A search target is a shard. The existing reduce (hits, totals, aggregations) already runs over several
  targets, so several shards need no new reduce. `preference=_shards:…` keeps only the named shards;
  `search_type=dfs_query_then_fetch` gives the BM25 compiler the searchers of every target, so document frequencies
  and average field lengths are summed over them.
- **Replicas.** `number_of_replicas` is any whole number. One node cannot hold a copy of its own shard, so replicas
  are reported unassigned and an index that asks for one is yellow, as on a one-node OpenSearch. `wait_for_status`
  polls until `timeout` and answers 408 with `timed_out`.
- **Cluster settings.** A fixed list of commonly set cluster settings is validated and kept (persistent ones in
  `<data_dir>/cluster_settings.json`). They have no effect on one node; unknown ones get OpenSearch's
  `settings_exception`.

## Consequences

- Indices created before this change read `number_of_shards` 1 and open as before.
- Health turns yellow for indices with replicas, which is what OpenSearch reports. A script that waits for green on
  such an index now times out, as it would on a one-node OpenSearch; the fix is the same (`number_of_replicas: 0`).
- A custom `routing` parameter is still refused: hits do not store `_routing`, and the `_id` always routes.
- Multi-node clustering (C3, C4 in the clustering plan) can move shards without changing where documents live.
