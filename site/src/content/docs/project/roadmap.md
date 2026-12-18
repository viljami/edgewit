---
title: Roadmap
description: What is done, what comes next, and what waits for you to tell us you need it.
---

Edgewit's plan is public, and the order is open to discussion. If something here matters to you, or something
missing does, say so in [GitHub Discussions](https://github.com/viljami/edgewit/discussions): demand decides the
order of the later items.

## Done

- The OpenSearch-compatible single node: indices, explicit mappings, documents, `_bulk`, search, aggregations and full
  text, tested against OpenSearch 3.10.1 on amd64 and arm64.
- Durable writes with a write-ahead log, crash recovery and graceful shutdown.
- Token auth (Bearer and Basic) and index definition files.
- Aliases, index templates, rollover, `_msearch`, `_mget`, `_delete_by_query`, `_stats`, data retention, index
  rollups and Index State Management.
- Indices with several shards, routed as OpenSearch routes them, and the cluster and node APIs (`_nodes`,
  `_cluster/settings`, `_cat/health`, `_cat/nodes`, `_cat/shards`). See
  [where compatibility stands](../../blog/compatibility-status/).
- **Clustering:** discovery and an elected cluster manager (Raft), primaries and replicas spread over data nodes,
  failover to an in-sync replica without losing acknowledged writes, `_mget`, `_stats`, ISM and rollups across the
  cluster, voting exclusions, and mutual TLS between nodes. See
  [Clustering is here](../../blog/clustering-is-here/). Copies move onto nodes that join, searches read replicas,
  and a single node's data moves into the cluster it joins.
- `_reindex`, `_update_by_query`, and snapshots and restore to a file system repository.
- `query_string` and `?q=` searches, and `dynamic: true` mappings. See
  [Search like a shell, map like OpenSearch](../../blog/query-string-and-dynamic-mappings/).
- **Grafana:** its OpenSearch data source works end to end, for dashboards, Explore and alerting, and CI tests it
  against a real Grafana. See [Grafana dashboards on Edgewit](../../blog/grafana-on-edgewit/).
- Nine rounds of performance work, among them columnar aggregations, block-max skipping for BM25, block min/max for
  sorts and histograms, and faster phrases and wildcards. Edgewit now serves more requests per second than OpenSearch
  in our benchmark. See the [release post](../../blog/introducing-edgewit/).

## Next

- **Tail latency under load.** Edgewit's throughput is ahead, but its p99 with many clients is higher than
  OpenSearch's: the slowest searches hold up the rest.
- **Leading wildcards.** The search where Edgewit is furthest behind. The remaining ideas, such as a reversed or n-gram
  term index, are in [Phrase and wildcard searches](../../blog/phrase-and-wildcard-next/).
- **Streams in through sidecars.** `_bulk` becomes the documented ingestion contract for sidecars: commit the stream
  offset only after `_bulk` returns, use a stable `_id` so retries are harmless. A first-party sidecar for
  [Apache Iggy](https://iggy.apache.org/) is the first planned connector.
- **OpenSearch Dashboards.** First Dashboards starting on Edgewit with its saved objects, then Discover, then
  visualizations and dashboards.
- **Benchmarks against Quickwit and OpenSearch.** The same data, ingest and queries, comparing memory, image size,
  throughput and latency.
- **Allocator investigation.** Whether a platform-agnostic allocator (such as mimalloc or snmalloc) beats the system
  allocator under tokio's many threads. jemalloc is not an option.
- **Performance and size targets,** after the comparison: hard memory, image size and latency targets, set from the
  benchmark data and enforced in CI.

## Later, if you need it

These are designed or sketched, and wait for users who need them:

- **More clustering.** Balancing by shard size and disk space, and stream-fed replicas (shape B of [the clustering plan](../../blog/clustering-plan/)). Tell us
  which you need.
- **A change feed** (`_changes` from a `_seq_no`), so other systems can follow an index.
- **WebAssembly transforms** in the sidecar, for custom per-message code without rebuilding anything.
- **More of OpenSearch:** dynamic templates and `numeric_detection`, regular expressions and fuzzy terms in `query_string`, component templates, incremental snapshots and other repository types, a
  metrics endpoint, and the `ip`, `nested` and `geo_point` types.
- **Users and access control,** as in OpenSearch's security plugin: users, roles mapped to index and cluster
  permissions, and read-only access, in place of the one shared token. Document- and field-level security and
  tenants would come after that, if anyone needs them.
