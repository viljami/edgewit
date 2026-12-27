# 0403: Streaming bulk

- Date: 2026-12-27
- Builds on: `_bulk` (spec §5)

## Context

A log shipper that sends `_bulk` requests has to choose their size. Large ones wait for documents, small ones cost a
round trip each. OpenSearch's `POST /_bulk/stream` takes one request that stays open: the client sends operations when it
has them, and the server answers each batch while the request goes on.

OpenSearch's distribution cannot do it. It answers `The engine does not support HTTP streaming…` until the plugin
`transport-reactor-netty4` is installed and `http.type` is `reactor-netty4`.

## Decision

- **`POST` and `PUT /_bulk/stream` and `/{index}/_bulk/stream` work without a plugin or a setting**, over HTTP/1.1 and HTTP/2.
- **Each batch is a `_bulk` of its own.** It goes to the cluster's own `_bulk` with the caller's identity, so permissions, pipelines,
  indexing pressure, routing to shards and the audit log are those of `_bulk`. Its answer is written to the response at once,
  followed by `\r\n`.
- **When a batch is written** follows OpenSearch: after each chunk by default, after `batch_size` operations, after `batch_interval`, or
  whichever comes first when both are given. A batch is also written at 4 MB, so that a long interval cannot fill the memory.
- **A refused batch ends the stream**, with the error as its last answer. A document that fails does not: it is an item of its batch's
  answer, as in `_bulk`.
- **`http.max_content_length` limits one operation, not the stream**, which has no end by design.

## Differences that stay

The behaviour was recorded on OpenSearch 3.10.1 with the plugin, over raw connections with 23 kinds of streams.

- OpenSearch reads each HTTP chunk on its own, and drops an action whose document comes in the next chunk without a word. A client
  does not choose how a proxy cuts its body into chunks, so Edgewit reads lines across chunks and drops nothing.
- For the same reason `batch_size` counts operations. OpenSearch counts chunks, which hold one operation each when a client follows its
  documentation.
- What is left unfinished at the end is refused as `_bulk` refuses it. OpenSearch says so only when it is alone in its chunk.

CI compares Edgewit with OpenSearch's distribution, which cannot stream. So the tests of streams are Edgewit's own.

## Consequences

- A stream holds a connection and at most one batch of memory, which counts towards indexing pressure.
- A node that shuts down waits for open streams as for any request, and then closes them. A client sends again what was not
  answered.
