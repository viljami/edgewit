# 0119. The first write creates the index

Status: accepted. Supersedes Q13 of the spec. Spec §5 ("Missing index").

## Context

OpenSearch creates a missing index when a document is written to it, and log shippers and client examples count on it.
Edgewit answered 404 (Q13), as OpenSearch does with `action.auto_create_index: false`, though `_cluster/settings`
showed that setting as `true`.

## Decision

- **A write creates its index through the path `PUT /{index}` takes,** without a body: name checks, the matching
  template, ISM and, in a cluster, the manager's queue. Nothing new creates indices.
- **On by default, as in OpenSearch.** `action.auto_create_index` takes effect with `true`, `false` and lists of
  patterns, and its refusals have OpenSearch's words.
- **A single node creates the index after the ingest pipelines ran,** since a pipeline may name another index. The
  pipelines of an index that does not exist yet come from its template, as before.
- **In a cluster the coordinating node asks first.** It must know the shard to send the document to, so it has the
  manager create the index, waits until its own state holds it, and then routes. Two nodes that race both ask: the
  manager runs one request after the other, the second finds the index there, and its node waits for the state too.
- **A write that arrives between the manager's catalog and the published state waits** for the state that places the
  shards, rather than answering 503. Before this change no client knew of an index that early.

## Consequences

- A client that relied on the 404 for a mistyped name must set `action.auto_create_index` to `false` or a list. The
  sidecar kept its documents until someone created the index; now its first request does.
- **Documented divergences.** In a cluster the index is created before the whole request is checked, so a request
  refused for a missing pipeline or half a condition may leave an empty index. Transient cluster settings stay on the
  manager, so only a persistent `action.auto_create_index` applies on every node.
