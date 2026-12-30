---
title: Developer deep dive
description: How Edgewit works under the hood, what it implements, how it stays compatible with OpenSearch, and its limits.
---

This page is the technical picture for developers and operators. For the short version, read
[Why Edgewit](../../getting-started/introduction/).

## What Edgewit is

Edgewit is a search and analytics server written in Rust on [tantivy](https://github.com/quickwit-oss/tantivy), the Rust
full-text search library. It is one binary, and one container image, for amd64 and arm64. It runs as one node, or as a
cluster of nodes with replicas.

It speaks **most of the OpenSearch REST API**; the compatibility page [measures how much](../compatibility/#api-parity). Each endpoint it implements follows the OpenSearch 3.10.1
documentation: request format, response fields, status codes and error `type` values.

## A write

1. `security` signs the request in and checks the user's roles for the action and the index.
2. A missing index is created from its template, and new fields are mapped, before anything is written.
3. The document goes to a shard by the murmur3 hash of its `_id`, or of its `routing`, as in OpenSearch.
4. It is appended to the shard's write-ahead log, and the log is fsync'd. In a cluster the in-sync replicas do the same.
5. The answer goes out. The document can be read by `_id` at once.
6. A refresh, every second by default, commits it to a tantivy segment, and searches find it.

A `_bulk` body is read as a stream and written 1000 operations or 4 MiB at a time, with one fsync per index and batch.
See [Durability](../durability/).

## A search

1. The search waits for its place: one and a half per core, plus one, run at once and 1000 more wait.
2. Every shard runs it, each on one copy, on this node or another. Its memory for hits and buckets counts against a
   limit of 60% of the node's memory.
3. The answers are merged. `terms` counts are exact, because each shard returns every term's count and not its top few.
   `cardinality` is exact up to its `precision_threshold` and estimated past it.

Block-level minimum and maximum values and score bounds let sorts, ranges, histograms and `match` queries skip blocks of
documents that cannot change the answer. The [benchmarks](../benchmarks/) show what that gives against OpenSearch and
Quickwit on the same data.

## What it implements

- **Documents and indices:** all the document APIs, `_bulk`, `_reindex` and by-query requests, aliases, templates,
  rollover, close and open.
- **Search:** structured, full-text, fuzzy, regular expression, query string and geo queries, [vectors](../../guides/vector-search/), 35 language analyzers, [custom
  analyzers](../../guides/custom-analyzers/), 28 bucket, 16 metric and 15 pipeline aggregations, scroll and point in time.
- **[SQL and PPL](../../guides/sql/)**, with joins and subqueries in SQL.
- **Ingest pipelines** with 45 processors, `script`, `grok` and `dissect` among them.
- **Lifecycle:** Index State Management, index rollups, [transforms](../../guides/transforms/), data retention, and scheduled
  [snapshots](../../guides/backups/) to a directory, S3, Azure or Google Cloud.
- **[Models](../../guides/models/),** in Edgewit or over the network: search by meaning, ranking, answers, agents and their memory.
- **[Alerting](../../guides/alerting/) and [anomaly detection](../../guides/anomaly-detection/)** over whatever comes in.
- **[Clusters](../../guides/clustering/):** Raft-elected manager, replicas and failover, disk watermarks, zones, and
  [search and replication between clusters](../../guides/remote-clusters/).
- **[Security](../../guides/users-and-roles/):** users, roles, document- and field-level security, field masking, API
  keys, Dashboards tenants and [audit logs](../../guides/audit-logs/).
- **Its own additions:** [index definition files](../../guides/index-definitions/), a
  [change feed](../../guides/change-feed/) and [sidecar plugins](../../guides/plugins/).

The [compatibility page](../compatibility/) lists every endpoint, query, aggregation and field type, and what is missing.

## How it stays compatible

OpenSearch is the source of truth. `GET /` reports version 3.10.1 with `distribution: "opensearch"`, because clients such
as Grafana's data source choose their query format from it. CI, on every change:

- runs each compatibility test against a real OpenSearch 3.10.1 and against the Edgewit image, on amd64 and arm64. A test
  that fails on OpenSearch is a wrong test;
- compares every language analyzer with OpenSearch, word by word;
- drives a real OpenSearch Dashboards (Discover, visualizations, TSVB, Timeline, dashboards) and a real Grafana (panels,
  logs, alert rules);
- writes with OpenSearch's Python and JavaScript clients and with Fluent Bit.

## Limits

- **Painless in updates, copies and ingest pipelines only** (35.1.0). Pipeline aggregations take arithmetic, comparisons and `if`; queries take no scripts.
- **Private networks.** Edgewit serves HTTPS, limits connections and request sizes, and blocks an address after 10 failed
  logins, but it is not tested against the open internet.

## Runtime

The global allocator is mimalloc, which reads the page size when it starts, so one image runs on 4K, 16K (Raspberry Pi 5)
and 64K-page kernels. Configuration is one TOML file or environment variables, OpenSearch's names included. On `SIGTERM`
the server finishes requests for up to five seconds, commits every index and exits.

## Source and design

The code, the specification (`docs/spec.md`), the architecture notes (`docs/architecture.md`) and every design decision
(`docs/adr/`) are in the [repository](https://github.com/viljami/edgewit).
