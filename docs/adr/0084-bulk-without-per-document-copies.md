# 0084. `_bulk` without per-document copies of the index

Status: accepted. Spec §5 `_bulk`. Third of three milestones of "smaller on disk, faster `_bulk`".

## Context

A profile of `_bulk` on the http_logs comparison spent a fifth of its time allocating, copying and freeing. Each
operation cloned the index's `IndexMeta`, mappings and settings included, twice (once for its shard batch, once for
the closure that decides the write), and cloned its payload, the document source, once more.

## Decision

- **One `Arc<IndexMeta>` per index per request.** `execute` resolves each index once, as before, and shares it with
  every operation and batch. A `dynamic: true` mapping update replaces the shared value with a new `Arc`, so
  operations decided earlier keep the mapping they were checked against, as before.
- **The payload moves** into the write's decision instead of being cloned; the item keeps only the action, index
  and id.

## Measured

`http_logs`, 2.7M documents, 4 `_bulk` clients of 5,000, Edgewit alone in Docker with 2 CPUs on a 4-core amd64
container:

| build | ingest s | docs/s |
|---|---:|---:|
| ADR 0082 (compact ids, zstd) | 39.3 | 68,838 |
| + ADR 0083 (generated ids skip lookup and delete) | 32.2–33.5 | 80,959–84,201 |
| + this ADR | 28.0 | 96,802 |

OpenSearch 3.10.1 loaded the same data at 70,163 and 73,881 docs/s in two three-way runs with the same limits.

## Left for later

The source is still parsed twice per document: once to check it against the mapping, once to extract the indexed
values when it is applied.
