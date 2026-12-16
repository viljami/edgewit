---
title: What is Edgewit?
description: A single-node search and analytics engine that speaks a subset of the OpenSearch REST API.
---

Edgewit is a single-node search and analytics engine built on [tantivy](https://github.com/quickwit-oss/tantivy), the
Rust full-text search library. It speaks a **subset of the OpenSearch REST API**, and every endpoint it implements
behaves as the OpenSearch documentation says. Existing OpenSearch clients and tools work unchanged for that subset.

It is built for places where a JVM cluster is too much: a private network, a VPC, a factory floor, a Raspberry Pi 4
or 5. It is **not** meant to face the public internet on its own; put a reverse proxy with TLS in front of it.

## What you get

- **Documents and indices:** create indices with explicit mappings and one or more shards, index, get, update and
  delete documents, `_mget`, `_delete_by_query`, and stream large `_bulk` loads with backpressure.
- **Search:** `match_all`, `term`, `terms`, `range` (with date math), `exists`, `ids`, `bool`, sorting, paging,
  `search_after`, `_source` filtering, `track_total_hits`, `collapse` and `_msearch`.
- **Full text:** the `text` type with the `standard`, `simple`, `whitespace`, `keyword` and `stop` analyzers;
  `match`, `match_phrase`, `multi_match`, `prefix` and `wildcard`, scored with BM25 as OpenSearch scores them.
- **Aggregations:** `terms`, `histogram`, `date_histogram`, `range`, and the metrics `avg`, `min`, `max`, `sum`,
  `stats`, `value_count`, `percentiles`, `cardinality` and `top_hits`, with sub-aggregations.
- **Index management:** aliases, composable index templates, rollover, Index State Management, index rollups, data
  retention and `_stats`.
- **Durability:** every acknowledged write is fsync'd to a write-ahead log first, and recovery replays it after a
  crash. See [Durability](../../reference/durability/).
- **Operations:** one TOML file or environment variables, optional token auth (Bearer or Basic), index definition
  files, graceful shutdown, and an OpenAPI document served by the server itself.

## How it stays compatible

OpenSearch is the source of truth. Edgewit reports OpenSearch 3.10.1 from `GET /`, follows that version's
documentation, and CI runs every compatibility test twice: against a real OpenSearch 3.10.1 and against the Edgewit
image, on amd64 and arm64. A test that fails on real OpenSearch is a wrong test.

Where Edgewit differs, it says so. The few documented differences (such as `dynamic: strict` being the default) are
listed in [OpenSearch compatibility](../../reference/compatibility/). An endpoint or option Edgewit does not support
answers with an OpenSearch-shaped error that says so, never with a silently different result.

## What it is not

- **Not a cluster.** One node; an index may have several shards, but they all live on it. Clustering across nodes is
  [on the roadmap](../../project/roadmap/), and we want to hear from you before we build it.
- **Not all of OpenSearch.** No scripts (Painless), ingest pipelines, `query_string`, `ip`, `nested` or `geo_point`
  fields yet. See [compatibility](../../reference/compatibility/).
- **Not dynamic by default.** Mappings are explicit. A document with an unmapped field is rejected unless the index
  says `dynamic: false`.
