# 0455: One request by its name, in the answer, the tasks and the log

- Date: 2026-12-28

## Context

A proxy gives a request an id in the header `X-Request-Id`, and OpenSearch 3.10.1 sends it back, shows it in tasks and limits its length.
Edgewit did so with `X-Opaque-Id` alone. What a client had really sent could not be seen: the log had no line for a request, and its level could
change only with a restart, which often takes the fault away too.

## Decision

- **`X-Request-Id` comes back in every answer,** errors included, and is in the `headers` of the request's tasks on every node.
- **A name is one name.** Two different values of either header, an empty `X-Request-Id` and one longer than `http.request_id.max_length`
  (128, 16 to 1024) are a 400 with OpenSearch's texts. These requests worked before, so this is a new major version.
- **`logger.<name>` sets the level of a part of the server while it runs.** The names are `_root`, `org.opensearch`, `org.opensearch.http`,
  `org.opensearch.http.HttpTracer`, and Edgewit's own modules, such as `edgewit.insights`. `null` goes back to `log.level`.
- **Any other name is a 400,** where OpenSearch takes every name. A level for a part that does not exist would change nothing and tell nobody.
- **The request log is OpenSearch's:** `logger.org.opensearch.http.HttpTracer: trace` writes a line when a request comes and one when it is answered.
  `http.tracer.include` and `http.tracer.exclude` are patterns of paths.
- **The second line says how long the answer took,** where OpenSearch says `success [true]`. Both lines have the `X-Request-Id`, which OpenSearch
  leaves out, because the log is where one looks for it.

## Consequences

- The log has the paths with their parameters, so a search in `?q=` is in it. Bodies and other headers are not.
- With the request log off, a request costs one more look at the level.
- `logger.*` counts for all nodes of a cluster. `log.level` remains each node's own.
