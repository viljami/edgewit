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
- Seven rounds of performance work, among them columnar aggregations, lazy scorers, block-max skipping for BM25 and block
  min/max for sorts and histograms. See the [release post](../../blog/introducing-edgewit/).

## Next

- **Throughput under concurrent load.** One client is close to OpenSearch or ahead of it on most searches; with many
  clients OpenSearch still serves more requests per second. That is the current work.
- **Phrase and wildcard searches.** The two searches where Edgewit is furthest behind. The ideas are written up in
  [Phrase and wildcard searches: what comes next](../../blog/phrase-and-wildcard-next/); implementing them is
  scheduled after the throughput work.
- **Streams in through sidecars.** `_bulk` becomes the documented ingestion contract for sidecars: commit the stream
  offset only after `_bulk` returns, use a stable `_id` so retries are harmless. A first-party sidecar for
  [Apache Iggy](https://iggy.apache.org/) is the first planned connector.
- **Performance and size targets.** Hard memory, image size and latency targets, set from the benchmark data and
  enforced in CI.
- **`query_string`.**

## Later, if you need it

These are designed or sketched, and wait for users who need them:

- **Clustering.** Multi-shard indices first, then a search router over several nodes. Read
  [the clustering plan](../../blog/clustering-plan/) and tell us which shape you would run.
- **A change feed** (`_changes` from a `_seq_no`), so other systems can follow an index.
- **WebAssembly transforms** in the sidecar, for custom per-message code without rebuilding anything.
- **More of OpenSearch:** `dynamic: true`, aliases, `_msearch`, `_delete_by_query`, retention and rollover,
  snapshots, a metrics endpoint, and the `ip`, `nested` and `geo_point` types.
