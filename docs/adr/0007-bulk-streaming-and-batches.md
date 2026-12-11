# 0007. `_bulk`: streamed NDJSON, batches with one fsync per index, and the memory benchmark

Status: accepted (M4). Spec §3 D1, §5 `_bulk` and HTTP streaming, §8a.

## Decision

- **Where it lives.** `edgewit-core::bulk` parses NDJSON one line at a time (`Parser`) and runs a batch of
  operations (`execute`). `edgewit::bulk` reads the body, splits it into lines, gathers batches and renders the
  response. `POST` and `PUT` on `/_bulk` and `/{index}/_bulk` are the same, as in OpenSearch.
- **Streaming and backpressure.** The handler reads the body frame by frame (`http_body_util::BodyExt::frame`),
  never as one buffer. Bytes after the last newline wait in a buffer for the next frame. A batch is written once it
  holds 1000 operations or 4 MiB of source lines, and the next frame is read only after that write returns. While a
  batch is written nothing reads the socket, so hyper's buffers fill and TCP flow control (HTTP/2 flow control on
  h2c) holds the client back. Memory for the body is one batch plus one partial line.
- **Group commit (D1).** `Shard::write_batch` takes a batch's operations for one index under the shard's lock,
  decides each against the document's state (earlier operations of the same batch included), appends all their WAL
  records with **one fsync**, then applies them. An operation refused by its checks (a mapping error, a version
  conflict, a missing document) uses no `_seq_no` and is its item's error; the others still run. `_doc`, `_create`
  and `_update` are a batch of one. A failed append or fsync fails the request.
- **Parsing.** OpenSearch's request-level checks fail the whole request with its 400 and wording, as the oracle
  records them: a malformed or unknown action line, an unknown metadata field, a missing `_index` or `_id`, an id
  over 512 bytes, an update body that does not parse (positions relative to its line), an update without `doc`,
  a body without a final newline, an empty body, and a body with no complete operation ("no requests added"). Only
  the first field of an action line counts, in document order. A blank line where an action is expected is
  skipped. An action without its source line at the end of the body is dropped.
- **Per-item failures** are items of a 200 with `errors: true`: `{type, reason}` plus `index`, `index_uuid`,
  `shard` where OpenSearch has them, never `root_cause`. A blank source is `mapper_parsing_exception` "failed to
  parse, document is empty". An `_index` no index can have is `invalid_index_name_exception` with `index_uuid`
  `_na_`. A missing index is a 404 `index_not_found_exception` item (spec §5: no auto-create); the oracle cannot
  show this, as it auto-creates, so an Edgewit e2e test covers it.
- **Item fields.** A noop update item has `_shards` 1/1 (unlike a single `_update`'s 0/0) and status 200; a delete
  of a missing document is a 404 `not_found` item. `?refresh=true` refreshes every index written to and adds
  `forced_refresh: true` to each item; `wait_for` refreshes without it (ADR 0006).

## Divergences

- **A request that fails after its first batch keeps the batches written before the failure.** OpenSearch parses
  the whole body before running anything, so a malformed line refuses everything. Edgewit cannot both stream and
  hold everything back. A body that fits one batch (1000 operations, 4 MiB) behaves exactly like OpenSearch,
  because the last batch waits for the end of the body. An Edgewit e2e test pins the larger case.
- **`items` is held in memory** until the response is sent, about 200 bytes per operation. Streaming the response
  too would need the `errors` flag, which comes first in OpenSearch's output, before it is known.

## Memory benchmark (§8a)

`crates/edgewit-bench` (never shipped) starts the image on a fresh volume, creates one index with keyword, numeric
and date fields, and `_bulk`-loads a deterministic dataset in steps (default 1M documents in steps of 100k, 10k
per request). After each step it records RSS from the container's own cgroup (`anon + file_mapped` on v2,
`total_rss + total_mapped_file` on v1: resident memory without the page cache) and `du -sb /data`. It writes
`bench/memory.csv` and prints the idle RSS after the last commit; `edgewit-bench chart` renders the CSV as Mermaid
`xychart`s per architecture for `docs/benchmarks.md` and the CI job summary.

## Consequences

- A client that sends one huge bulk is paced by the server's disk instead of its memory.
- Batches of 1000 amortize the fsync: the benchmark loads 1M documents in about 30 s on a 4-core cloud container.
- The CI step that runs the benchmark on both architectures belongs in `.github/workflows/ci.yml`, which is
  human-owned.
