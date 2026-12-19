---
title: Developer deep dive
description: How Edgewit works under the hood, what it implements, how it stays compatible with OpenSearch, and its limits.
---

This page is for developers and operators who want the technical picture. For the short version, read
[Why Edgewit](../../getting-started/introduction/).

## What Edgewit is

Edgewit is a search and analytics engine written in Rust and built on
[tantivy](https://github.com/quickwit-oss/tantivy), the Rust full-text search library. It ships as one binary
(and a container image) for amd64 and arm64. The global allocator is mimalloc, which reads the page size
at runtime, so the same image runs on 4K, 16K (Raspberry Pi 5) and 64K-page kernels.

It speaks a **subset of the OpenSearch REST API**, and every endpoint it implements behaves as the OpenSearch 3.10.1
documentation says: the same request format, response fields, status codes and error `type` values. Existing
OpenSearch clients and tools work unchanged for that subset. It runs as one node, or as a cluster of nodes with
replicas.

It is built for places where a JVM cluster is too much: a private network, a VPC, a factory floor, a Raspberry Pi 4
or 5. It does not terminate TLS for HTTP and is **not** meant to face the public internet on its own; put a reverse
proxy with TLS in front of it.

## What it implements

- **Documents and indices:** create indices with explicit mappings and one or more shards, index, get, update and
  delete documents, `_mget`, `_delete_by_query`, `_update_by_query`, `_reindex`, and stream large `_bulk` loads with
  backpressure.
- **Search:** `match_all`, `term`, `terms`, `range` (with date math), `exists`, `ids`, `bool`, `query_string`,
  sorting, paging, `search_after`, `_source` filtering, `track_total_hits`, `collapse` and `_msearch`.
- **Full text:** the `text` type with the `standard`, `simple`, `whitespace`, `keyword` and `stop` analyzers;
  `match`, `match_phrase`, `multi_match`, `prefix` and `wildcard`, scored with BM25 as OpenSearch scores them.
- **Aggregations:** `terms`, `histogram`, `date_histogram`, `range`, and the metrics `avg`, `min`, `max`, `sum`,
  `stats`, `value_count`, `percentiles`, `cardinality` and `top_hits`, with sub-aggregations and pipeline
  aggregations.
- **Index management:** aliases, composable index templates, rollover, Index State Management, index rollups, data
  retention, snapshots to an `fs` repository and `_stats`.
- **Clustering:** nodes find each other from seed hosts, elect a cluster manager, spread primaries and replicas over
  the data nodes and keep every acknowledged write when a node is lost. Every node answers the whole API. See
  [Running a cluster](../../guides/clustering/).
- **Access control:** OpenSearch's security plugin model, on by default as in OpenSearch: internal users, roles,
  role mappings and action groups over HTTP Basic, with the `/_plugins/_security/` REST API. See
  [Authentication](../../guides/authentication/) and [Users and roles](../../guides/users-and-roles/).
- **Operations:** one TOML file or `EDGEWIT_*` environment variables, index definition files, graceful shutdown, and
  an OpenAPI document served by the server itself (`GET /_edgewit/openapi.json`), which the
  [API reference](../../api/) is generated from.

## Durability

Every acknowledged write is appended to an fsync'd write-ahead log before the response is sent. Recovery replays the
log after a crash, so an acknowledged write survives `kill -9` and power loss. CI proves it with a crash test. In a
cluster, copies are written synchronously to the in-sync replicas before the write is acknowledged. See
[Durability](../durability/).

## Exact aggregations

`terms` bucket counts are exact on any number of shards, where OpenSearch estimates them from each shard's top
buckets: the same answer every time, on every machine. `cardinality` is exact up to its `precision_threshold`.

## Memory and speed

The [benchmarks](../benchmarks/) compare Edgewit with OpenSearch and Quickwit on the `http_logs` data set: per-search
latency (p50 and p90), throughput under concurrent load, resident memory after the searches and disk use. Every
number on this site is generated from the results files in `bench/compare/results/`, never written by hand.

## How it stays compatible

OpenSearch is the source of truth. Edgewit reports OpenSearch 3.10.1 with `distribution: "opensearch"` from `GET /`,
because clients such as Grafana's data source choose their query format from it. CI runs every compatibility test
twice: against a real OpenSearch 3.10.1 container and against the Edgewit image, on amd64 and arm64. A test that fails
on real OpenSearch is a wrong test.

CI also runs a real OpenSearch Dashboards (Discover, visualizations, TSVB, Timeline, dashboards) and a real Grafana
(time series, terms, percentiles, pipeline metrics, logs and alert rules) against every build.

Where Edgewit differs, it says so. The few documented differences (such as `ignore_above` not skipping long values) are
listed in [OpenSearch compatibility](../compatibility/). An endpoint or option Edgewit does not support answers with an
OpenSearch-shaped error that says so, never with a silently different result.

## Limits

- **Small clusters.** A cluster is for a handful of nodes: copies are written synchronously and balanced by count, one
  move at a time. See [Running a cluster](../../guides/clustering/) for what it does and does not do.
- **Not all of OpenSearch.** No scripts (Painless) beyond arithmetic in pipeline aggregations, no ingest pipelines,
  and no `nested` fields as separate documents yet. Document- and field-level security work on a single node only. See
  [compatibility](../compatibility/).
- **Explicit mappings by default.** A document with an unmapped field is rejected unless the index says
  `dynamic: true` (map it, as OpenSearch does) or `dynamic: false` (keep it unindexed).

## Source and design

The code, the specification (`docs/spec.md`), the architecture notes (`docs/architecture.md`) and every design
decision (`docs/adr/`) are in the [repository](https://github.com/viljami/edgewit).
