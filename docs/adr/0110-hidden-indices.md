# 0110. Hidden indices

Status: accepted. Spec §4 (index settings, multi-target paths, index templates), §5 (`_msearch`).

## Context

OpenSearch marks an index hidden with `index.hidden`: a wildcard then skips it, unless the request asks for hidden
indices with `expand_wildcards`. Data streams, which come next, keep their backing indices hidden. Edgewit refused the
setting, and accepted `expand_wildcards` on some APIs without doing anything with it.

Many places read an index expression: the handlers, the permission check in front of them, the audit log, and the
nodes a request is sent on to. If one of them expanded a wildcard differently from the others, a hidden index could be
shown to a user without permission on it.

## Decision

- **A wildcard skips a hidden index in the one place that resolves expressions** (`Catalog::resolve`), unless the
  wildcard and the index name both start with a dot. An index is still reached by its name and by an alias.
- **A request that asks for hidden indices gets its expression rewritten before anything reads it:** each `*` becomes
  `**`, which matches the same names and reaches hidden indices too. So the permission check, the handler and the
  other nodes resolve one expression to the same indices, and nothing new is sent between nodes.
- **What shows hidden indices without being asked is what does so in OpenSearch:** `_alias`, `_cluster/health`,
  `_cluster/state` and `_cat/shards` without an index, and a snapshot. Reading aliases needs permission on the hidden
  indices too.
- **Templates follow OpenSearch:** one that matches every index may not set `index.hidden`, also not through a
  component template, and does not apply to an index created hidden.
- **The setting is stored with the settings of ADR 0104,** so the catalog and the cluster state keep their format, and
  an older release can still read them.

## Alternatives

- Adding the hidden indices to the expression by name: an index deleted between the rewriting and the search would then
  be a 404, which a wildcard never is. A test showed it.
- Passing the wildcard options along with every expression, as OpenSearch does: each of about 25 callers and the node
  messages would have to carry them, and one that forgot would leak or lose indices.

## Consequences

- **Documented divergence.** `expand_wildcards` with `closed`, `hidden` or `none` alone matches what `open` does (until ADR
  0207).
- A client that writes `**` itself reaches hidden indices, in OpenSearch it does not. It needs the same permissions.
- Monitoring (`_nodes/stats`, `_prometheus/metrics`) counts hidden indices.
