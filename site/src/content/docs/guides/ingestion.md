---
title: Streaming data in
description: The _bulk contract for producers that stream data into Edgewit, with every message arriving once.
---

Edgewit takes data through OpenSearch's [`_bulk`](https://docs.opensearch.org/latest/api-reference/document-apis/bulk/)
API. This page is the contract for anything that streams into it: how big a request should be, what an answer means,
when to retry, and how to make a retry harmless. An example sidecar in the repository follows it, for
[NATS JetStream](https://docs.nats.io/nats-concepts/jetstream) and [Apache Iggy](https://iggy.apache.org/).

## The `_bulk` contract

### An acknowledged item is durable

A per-item success (`status` 200 or 201) means the operation is in Edgewit's write-ahead log and the log is fsync'd.
It survives `kill -9` and power loss (see [Durability](../../reference/durability/)). Acknowledge your source, commit
your offset or delete your local buffer only for items that answered a success, never for a request that merely
returned 200: `_bulk` answers 200 when some of its items failed, with `"errors": true`.

### Make every retry harmless: `create` with a stable `_id`

Give each document an `_id` that comes from the data's own position or key, such as a stream name and sequence
number, and send it as a `create` action:

```json
{"create": {"_index": "logs", "_id": "EVENTS:1042"}}
{"service": "api", "latency": 12}
```

Sending the same `create` again answers a per-item 409 `version_conflict_engine_exception` and changes nothing.
Treat that 409 as success: the document is already there. With that rule, any request can be sent again after a
timeout, a dropped connection or a crash, and each document is still written once, with `_version` 1. An `index`
action with a stable `_id` is idempotent too, but a replay overwrites whatever another writer changed since.

Positions restart when a stream or topic is deleted and created again. Write a recreated stream into a new index,
or its new messages are taken for duplicates of the old documents.

### Batch size

Send at most **1000 operations and 4 MiB of documents** per request. Edgewit writes a `_bulk` body in batches of
that size, with one write-ahead-log append and one fsync per index and batch, so a request within one batch is
written in one step. Larger requests work, but if one fails after its first batch, the batches before the failure
stay written (where OpenSearch would refuse all of it). With stable `_id`s and `create`, sending the whole request
again is still safe. The body may not exceed `limits.max_body_bytes` (100 MB by default), nor
`indexing_pressure.memory.limit` (a tenth of the node's memory by default).

Leave `refresh` unset: documents become searchable within the index's `refresh_interval` (1 s by default), and
`?refresh=true` on every request costs a refresh per request.

### Ordering

Items of one request are applied in order. Requests sent at the same time are not ordered against each other. To
keep the order of a stream, send one request at a time per stream or partition, and acknowledge in order.

### What each answer means

| Answer | Meaning | What to do |
|---|---|---|
| Item 200 or 201 | Written and durable | Acknowledge |
| Item 409 `version_conflict_engine_exception` on a `create` | Written before | Acknowledge |
| Item 404 `index_not_found_exception` | The index does not exist; Edgewit never creates one on a write | Retry later; create the index (or an [index definition file](../index-definitions/)) |
| Item 429 or 5xx | Not written this time | Retry later |
| Any other item 4xx, such as `strict_dynamic_mapping_exception` or `mapper_parsing_exception` | The document itself is wrong | Do not retry; log it, or route it to a dead-letter store |
| Request 400 or 413 | The request was refused as a whole: a line that is not JSON, or a body over the limit | Split the request to find the document at fault |
| Request 429 `rejected_execution_exception` | The node is working on as many bytes of writes as it takes at once | Send the same request again later; if it is larger than the limit on its own, split it |
| Request 401 or 403 | Missing or wrong token | Fix the token; the data stays valid |
| Request 503 | Edgewit is recovering after a restart | Retry later |
| No answer: connection refused or reset, timeout | Unknown; some batches may be written | Retry the same request |

Retry with exponential backoff, and keep retrying: while you wait, your broker or buffer holds the data.

### Backpressure

Edgewit reads a `_bulk` body as it arrives and reads the next part only after the previous batch is written, so a
busy Edgewit slows the sender down through TCP flow control. When all clients together have more than
`indexing_pressure.memory.limit` in flight, 10% of the node's memory by default, further writes get a 429, as in
OpenSearch (3.58.0). Nothing of a refused request is written, unless it was sent without a `Content-Length`. Waiting for
each answer before sending the next request, and waiting longer after a 429, is all the flow control a producer needs.

## An example: the sidecar

The repository holds an example that follows this contract:
[`crates/edgewit-sidecar`](https://github.com/viljami/edgewit/tree/main/crates/edgewit-sidecar). It is **not part of
Edgewit**: it is not in the Edgewit image, CI does not build or test it, and it is no supported interface. It shows
what the contract makes possible, and is a starting point if you build your own.

`edgewit-sidecar nats` reads a NATS JetStream stream through a durable pull consumer; `edgewit-sidecar iggy` reads
every partition of an Apache Iggy topic. Each message, a JSON object, becomes a `create` with an `_id` from its place
in the broker (`<stream>:<sequence>`, or `<stream>:<topic>:<partition>:<offset>`), and is acknowledged to its broker
only after Edgewit acknowledged its document. A message delivered again answers 409 and is acknowledged; one Edgewit
rejects is logged and acknowledged, so it never blocks the stream. Its own tests stream three thousand messages
through it against real NATS and Iggy servers, `kill -9` the sidecar and then Edgewit in the middle, and check that
every message is exactly one document, written once.

```sh
cargo build --release --manifest-path crates/edgewit-sidecar/Cargo.toml
crates/edgewit-sidecar/target/release/edgewit-sidecar --help
```

Its [README](https://github.com/viljami/edgewit/tree/main/crates/edgewit-sidecar) and
[ADR 0030](https://github.com/viljami/edgewit/blob/main/docs/adr/0030-sidecar-ingestion.md) have the details.

## Ingest pipelines

A pipeline changes each document on its way in, as in OpenSearch. Store one, then name it on a write, in a `_bulk`
action, or in the index setting `index.default_pipeline`:

```sh
curl -u admin:changeme -X PUT localhost:9200/_ingest/pipeline/logs -H 'content-type: application/json' -d '{
  "description": "Clean up log lines",
  "processors": [
    { "date": { "field": "ts", "formats": ["ISO8601"] } },
    { "lowercase": { "field": "level" } },
    { "remove": { "field": "ts" } }
  ]
}'
curl -u admin:changeme -X POST 'localhost:9200/logs/_doc?pipeline=logs' -H 'content-type: application/json' \
  -d '{"ts": "2026-12-19T08:00:00Z", "level": "WARN", "message": "disk 91% full"}'
```

Try a pipeline on sample documents first with `POST /_ingest/pipeline/logs/_simulate` (add `?verbose=true` to see
each processor's output). `index.final_pipeline` runs after the others and may not move a document to another index.

Edgewit runs `set`, `append`, `remove`, `remove_by_pattern`, `rename`, `copy`, `dot_expander`, `lowercase`,
`uppercase`, `trim`, `urldecode`, `convert`, `bytes`, `split`, `join`, `sort`, `gsub`, `json`, `date`, `drop`, `fail`,
`pipeline` and `foreach`, with `ignore_missing`, `ignore_failure`, `on_failure` and Mustache templates. It has no
Painless, so a `script` processor or an `if` condition is refused when the pipeline is stored, and so is any other
processor. In a cluster a pipeline may not change `_index` or `_id`. See
[ADR 0042](https://github.com/viljami/edgewit/blob/main/docs/adr/0042-ingest-pipelines.md).

### Parsing log lines

`grok`, `dissect`, `kv`, `csv` and `html_strip` turn a raw line into fields. `grok` knows OpenSearch's 312 patterns
(`GET /_ingest/processor/grok` lists them) and takes your own in `pattern_definitions`:

```sh
curl -u admin:changeme -X PUT localhost:9200/_ingest/pipeline/access -H 'content-type: application/json' -d '{
  "processors": [
    { "grok": { "field": "message", "patterns": ["%{IP:client} %{WORD:method} %{URIPATHPARAM:path} %{NUMBER:bytes:int}"] } },
    { "kv": { "field": "path", "field_split": "&", "value_split": "=", "target_field": "query", "ignore_missing": true } },
    { "fingerprint": { "fields": ["client", "path"] } }
  ]
}'
```

`dissect` is faster than `grok` when the line has fixed delimiters (`%{ts} %{level} %{msg}`). `fingerprint` hashes
fields into a stable id, and `community_id` gives a network flow the id Zeek and Suricata use. `date_index_name` sends
each document to a dated index such as `logs-2026-12-01`; Edgewit never creates an index on write, so create each
dated index first. `_reindex` runs a pipeline on stored documents with `"dest": {"index": "...", "pipeline": "..."}`.
Grok runs on Rust's `fancy-regex`, so rare Oniguruma syntax may match differently. See
[ADR 0043](https://github.com/viljami/edgewit/blob/main/docs/adr/0043-ingest-parsing-processors.md).
