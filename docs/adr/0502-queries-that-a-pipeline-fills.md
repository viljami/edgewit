# 0502: Queries that a pipeline fills

- Date: 2026-12-30
- Extends: [ADR 0228](0228-search-pipelines.md) and [ADR 0496](0496-scripts-in-search-pipelines-and-transforms.md)

## Context

OpenSearch's `template` query is a query with places such as `"${name}"`. The processors of a search pipeline keep values under names, and OpenSearch puts them into the places when it rewrites the
search on the node that was asked.

## Decision

- **The places are filled when the request processors are through,** in the body of the search. What runs after that, such as the lookups of `terms`, sees a plain query, and nodes need no new message.
- **A `template` is one only where a query can be:** below `query`, `filter`, `must` and the like. An aggregation or a field may have that name.
- **`ml_inference` keeps what a model said** under the names of its `output_map`, as in OpenSearch, so it fills places as a script does.
- **Aliases and `percolator` fields refuse it,** as OpenSearch does: no pipeline runs for them.

## Differences that stay

- At most 10 templates inside each other. Each is read on its own, so that errors say where in it they are.
- A value that is no JSON, such as a list as the name of a field, has another cause in its error.
- OpenSearch gives an aggregation an empty `meta` when it fills a query in its `filter`; Edgewit does not.

## Consequences

- Of the queries of OpenSearch's core, only the deprecated `common` is left out.
