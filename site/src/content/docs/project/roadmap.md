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
- **OpenSearch Dashboards:** it starts on Edgewit and keeps its saved objects there; Discover (with highlighting),
  visualizations, TSVB, Timeline and dashboards work, and CI tests it against a real Dashboards. See
  [OpenSearch Dashboards on Edgewit](../../blog/opensearch-dashboards-on-edgewit/).
- **A faster allocator:** mimalloc replaced the C library's allocator, nearly doubling `_bulk` throughput with less
  memory, and runs unchanged on 4K, 16K (Raspberry Pi 5) and 64K-page kernels. See
  [Allocators and Edgewit](../../blog/allocators-and-edgewit/).
- Nine rounds of performance work, among them columnar aggregations, block-max skipping for BM25, block min/max for
  sorts and histograms, and faster phrases and wildcards. Edgewit now serves more requests per second than OpenSearch
  in our benchmark. See the [release post](../../blog/introducing-edgewit/).

## Next

- **Tail latency under load.** Edgewit's throughput is ahead, but its p99 with many clients is higher than
  OpenSearch's: the slowest searches hold up the rest.
- **Leading wildcards.** The search where Edgewit is furthest behind. The remaining ideas, such as a reversed or n-gram
  term index, are in [Phrase and wildcard searches](../../blog/phrase-and-wildcard-next/).
- **Streams in through sidecars.** `_bulk` becomes a documented ingestion contract for producers: batch sizes,
  ordering, retries, stable `_id`s so a retry is harmless, and how per-item errors and backpressure come back. Two
  first-party sidecars follow it: one for [NATS JetStream](https://docs.nats.io/nats-concepts/jetstream) and one for
  [Apache Iggy](https://iggy.apache.org/). Each acknowledges a message only after Edgewit acknowledged its document,
  so every message arrives once, also across restarts.
- **A test-strength audit.** A review of every test for softness: assertions weakened to pass, a `contains` where
  the whole answer is known, snapshots that hide the value they should assert, skipped cases, and expectations
  recorded from Edgewit where they should come from OpenSearch. Each test should test exactly what it claims, and
  any gap against the specification gets a test.
- **Benchmarks against Quickwit and OpenSearch.** The same data, ingest and queries, comparing memory, image size,
  throughput and latency.
- **Performance and size targets,** after the comparison: hard memory, image size and latency targets, set from the
  benchmark data and enforced in CI.

## Later, if you need it

These are designed or sketched, and wait for users who need them:

- **More clustering.** Balancing by shard size and disk space, and stream-fed replicas (shape B of [the clustering plan](../../blog/clustering-plan/)). Tell us
  which you need.
- **A change feed** (`_changes` from a `_seq_no`), so other systems can follow an index.
- **WebAssembly transforms** in the sidecar, for custom per-message code without rebuilding anything.
- **More of OpenSearch:** dynamic templates and `numeric_detection`, regular expressions and fuzzy terms in `query_string`, component templates, incremental snapshots and other repository types, a
  metrics endpoint, the `ip` and `geo_point` types, and `nested` fields as separate documents (today a `nested`
  field is stored as an object).
- **Users and access control,** as in OpenSearch's security plugin: users, roles mapped to index and cluster
  permissions, and read-only access, in place of the one shared token. Document- and field-level security and
  tenants would come after that, if anyone needs them.
