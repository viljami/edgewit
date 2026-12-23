# 0097. Custom `routing`

Status: accepted. Spec §5 (documents, search). Milestone C15 of the clustering plan ("admin without refusals"), part
1. Lifts the refusal of `routing` (ADR 0019).

## Context

OpenSearch places a document by its `routing` when a write gives one, else by its `_id`: the same murmur3 hash Edgewit
already uses for the `_id` (ADR 0019), over the routing value. Clients use it to keep one tenant's or one user's
documents on one shard, so a search with the same `routing` reads only that shard. The routing is part of the
document: a read, update or delete must give it to find the shard, the document shows it as `_routing`, and a mapping
with `"_routing": {"required": true}` refuses any write or single-document read without one. Edgewit refused the
`routing` parameter.

## Decision

- **Placement as OpenSearch's.** A write, read, update or delete with `routing` goes to `shard_of(routing)`, else
  `shard_of(_id)`; an empty `routing` is none. In a cluster the coordinating node routes `_doc`, `_create`, `_update`,
  `_explain`, `_bulk` and `_mget` the same way.
- **Where it is given:** the `routing` URL parameter of index, create, get, `HEAD`, delete, `_update`, `_explain`,
  `_bulk` (the default of every action) and `_mget`; a `_bulk` action's `routing`; an `_mget` entry's `routing`; an
  `_msearch` header's `routing`. OpenSearch's errors for `_routing` in a `_bulk` action or an `_mget` entry are kept.
- **Kept with the document.** The WAL record, the stored document and every copy of it (replicas, recovery, snapshots,
  the change feed and cross-cluster replication) carry the routing. A tantivy index's schema is fixed when it is
  created, so the routing is stored as a second value of the stored `_source` field: existing indices take routed
  documents without a rebuild, and a document without a routing is stored as before. `GET`, `_mget` and search hits
  show it as `_routing`; `_reindex` keeps it, as OpenSearch's default `dest.routing` (`keep`) does.
- **A search with `routing`** (comma-separated values) reads only the shards of those values in each index, as
  OpenSearch does: the shard's other documents are found too. `_search`, `_count` and `_msearch` take it; with
  `preference=_shards:` both apply.
- **`_routing.required`** is parsed, shown and refused as OpenSearch does: `true` or `false` only, no other parameter,
  and no change by `PUT /{index}/_mapping`. A write, read, update or delete without a routing then fails with
  OpenSearch's 400 `routing_missing_exception` (per item in `_bulk` and `_mget`).

## Consequences

- Multi-tenant clients that route by tenant, and tools that copy an index with its routings, work unchanged, on one
  node and in a cluster.
- Scroll and opening a point in time take `routing` and `preference` too (since 7.1.0; scroll accepted and ignored them
  before).
- `_delete_by_query` and `_update_by_query` take `routing` and `preference` (since 7.6.0) and read only those shards.
  Each document keeps its routing: an update by query lost it before. A search or by query request with an empty
  `routing` reads no shard, as in OpenSearch.
- `_reindex` takes `dest.routing` (since 7.6.0): `keep`, `discard` or `=<value>`.
- An ingest pipeline reads, sets and removes `_routing` (since 7.6.0). In a cluster the request's routing
  applies whatever the pipeline sets, because the pipeline runs on the node of the shard the request named.
- `index.number_of_routing_shards` and `index.routing_partition_size` place documents as OpenSearch does (since vNEXT).
  Before, Edgewit accepted the first and placed documents by the default, so an index created then keeps the default:
  the routing shards an index uses are stored with it, apart from the setting that is shown. A snapshot is restored
  document by document, so the restored index follows its setting. While a cluster still has a node from before, a new
  index gets the default placement, and one with `routing_partition_size` is refused (400).
- Queries find documents by `_routing` (since vNEXT). Each shard indexes the routing as a `keyword` term without doc
  values, so sorting, aggregating and collapsing on it are OpenSearch's 400s. Documents written before are found by it
  once they are written again, which `_update_by_query` does. The score is 1.0, as on any `keyword` field in Edgewit;
  OpenSearch scores it with BM25.
- An alias takes `routing`, `index_routing` and `search_routing` (since vNEXT). They are kept on the index, with the
  alias (ADR 0014). `index_routing` applies wherever a request names one document, after its pipelines ran; a request
  with another `routing` is refused. `search_routing` applies wherever shards are chosen. When a search's `routing` and
  its alias's have no value in common, every shard is read, as in OpenSearch: the alias's routing saves work, it is no
  filter. A pattern that matches an alias, and `_explain`, leave the routing out, as in OpenSearch. While a cluster has
  a node from before, an alias with a routing is refused (400): that node would write to other shards.
