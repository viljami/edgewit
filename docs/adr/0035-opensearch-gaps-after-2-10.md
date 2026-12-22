# 0035. The OpenSearch gaps closed after 2.10

Status: accepted. Spec §4 and §5; `docs/opensearch-gaps.md`.

## Context

`docs/opensearch-gaps.md` listed what Edgewit 2.9 lacked from OpenSearch 3.10 and proposed an order. Its first three
steps are the ones Dashboards' index management pages, monitoring tools and log and IoT data hit first: close and open,
`_flush` and `_forcemerge`, component templates, the remaining `_cat` endpoints, `_cluster/state`, the `ip` and
`geo_point` types, and the `composite` and `date_range` aggregations. Each had to fit the existing engine (one tantivy
JSON field `_fields` for every mapped value, raw-tokenized and fast) without a format change, because an index written
by 2.10 must open in 2.11.

## Decision

- **`ip` is a keyword of 32 hex digits.** An address, IPv4 or IPv6, is stored as its IPv6 form (IPv4 mapped to
  `::ffff:a.b.c.d`) written as 32 lowercase hex digits. Hex strings sort as the addresses do, so `range`, a CIDR
  `term` (a range from the network's first to its last address), `sort`, `search_after` and `terms` use the keyword
  column unchanged; rendering decodes the hex back to OpenSearch's text (IPv4 for a mapped address).
- **`geo_point` is a keyword `"lat,lon"`.** Every input form OpenSearch takes (object, `[lon, lat]`, `"lat,lon"`, WKT
  `POINT`, geohash) becomes one string; an array of two numbers is one point, not two values. `geo_bounding_box`
  (wrapping across the antimeridian) and `geo_distance` (haversine on OpenSearch's mean earth radius) test each
  candidate's column value. There is no spatial index: a geo query scans the documents the rest of the query leaves,
  which is fine for edge-sized indices. `term`, `terms`, `range` and plain sorts on a `geo_point` answer OpenSearch's
  errors; `value_count` is its only aggregation.
- **`composite` is a chain of the aggregations Edgewit already has.** Each source (`terms`, `histogram`,
  `date_histogram`) becomes one level of a hidden nested aggregation, run by the existing collectors and reduced across
  shards and nodes exactly as they are. After the reduction the tree is flattened into composite buckets, sorted by
  the sources' orders, started after `after` and cut at `size`, with `after_key`. Exact counts across shards come for
  free; the price is that each page computes every bucket, which edge cardinalities allow. ([ADR 0123](0123-faster-nested-buckets.md):
  only the page's buckets are rendered.)
- **`date_range` is `range` with dates.** The bounds take date math, the field's or the request's `format` and
  `time_zone`, and keys are rendered as dates.
- **Close and open keep the index on disk** and mark it closed in the catalog; reads and writes answer
  `index_closed_exception`, wildcards skip it, and `_cluster/state` shows OpenSearch's block `4`.
- **`_flush` is a refresh** (a refresh already commits tantivy and drops the WAL it covers), `_forcemerge` merges a
  shard's segments down to `max_num_segments`, and `_cache/clear` checks its indices and answers, since Edgewit keeps
  no query, request or fielddata cache.
- **Component templates** live beside index templates; an index template's `composed_of` merges them in order before
  its own `template`, as OpenSearch does.
- **The `_cat` endpoints and `_cluster/state` describe the node as it is.** `_cat/master`, `cluster_manager`,
  `pending_tasks`, `thread_pool`, `allocation`, `repositories`, `snapshots`, `segments` and `recovery` answer in
  OpenSearch's columns from Edgewit's own state; `_cluster/state` takes metric and index filters and shows the
  routing table, metadata (templates included) and blocks. `_cluster/health/{index}` and `level=indices` report per
  index; a missing index is red and waits for the timeout, as in OpenSearch.

## Consequences

- No on-disk format changes: an `ip` or `geo_point` field is a new mapping type over the existing column.
- `composite` with `missing_bucket` accepts the flag and leaves documents without a value out; `level=shards` in
  health is refused with a 400.
- A geo query's cost grows with the documents it tests. A spatial index (BKD-like) waits until a workload needs it.
- The remaining gaps (document- and field-level security, ingest pipelines, the tasks API, `_analyze`, SQL and PPL)
  stay in `docs/opensearch-gaps.md` as the next milestones.
