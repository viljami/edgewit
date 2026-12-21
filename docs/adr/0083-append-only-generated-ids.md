# 0083. Writes with a generated id skip the lookup and the delete

Status: accepted. Spec §3 D1, §5 `_bulk`. Second of three milestones of "smaller on disk, faster `_bulk`".

## Context

Every `_bulk` index operation looked its `_id` up (live map, then a term query on the tantivy searcher) to find the
current version, and queued a tantivy delete of that `_id` before adding the document. tantivy resolves each queued
delete against every segment at commit. For an id Edgewit has just generated (ADR 0082) neither can find anything:
no document can have an id that did not exist a moment ago. OpenSearch skips both for its auto-generated ids (its
"append-only" optimization). On the http_logs comparison, where every document gets a generated id, skipping them
raised `_bulk` throughput by about 27% on a local run.

## Decision

- **`Shard::write_all` takes `Write`s**: an id, the decision, and `generated`. `write_batch` (an id the client gave)
  is `write_all` with `generated: false`.
- **A generated write** reads no current version and no tombstone: the document is new, its version 1, its outcome
  `created`. It is added to tantivy without a delete (`Store::add`; `Store::put` is delete then add).
- **Only `_bulk` marks writes as generated**, for `index` and `create` actions without `_id`. `POST /{index}/_doc`
  and a cluster's coordinating node, which picks the id and forwards it as a `PUT`, keep the full path.
- **The WAL does not record it.** Recovery and replicas apply every record with the delete, as before: replay only
  covers records the last commit does not hold, so the delete finds nothing and costs only time.

## Consequences

- A client id that collides with a generated one still replaces it, since the client's write takes the full path.
- Replicas index generated writes at the old cost. Carrying the flag to them would need a WAL record field.
