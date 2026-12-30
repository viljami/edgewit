# 0503: Fields that scripts give

- Date: 2026-12-30
- Extends: [ADR 0488](0488-scripts-in-searches.md) and [ADR 0489](0489-scripts-in-aggregations.md)

## Context

A `derived` field has no values in the index. A Painless script gives them with `emit` once a search asks for them, so a mistake in a mapping is mended without a reindex. The mapping or the search itself
defines the field. OpenSearch puts the values of each document into an index in memory and runs the query on it.

## Decision

- **A query on a derived field runs on an index in memory,** as in OpenSearch, so every query means there what it means on a mapped field. That index holds the values of up to 512 documents, at most
  1 MB, and what a query made of a value is remembered: a field with few values costs one run of the query for each.
- **What fails ahead counts later.** An error of a script ends the search only once the search gets to its document.
- **The query runs last in a `bool`,** after the clauses that read the index, as other scripts do ([ADR 0488](0488-scripts-in-searches.md)).
- **Scripts have the limits of all others:** 10 seconds and 64 MB, and 1 MB of emitted values for one document.
- **A role holds.** A script does not run on documents that a role hides, does not see hidden fields, and is a 403 for users with masked fields.
- **A search with fields of its own gives them to its shards as it came.** Each node reads them again, so nodes need no new message.
- **`search.derived_field.enabled` and `index.query.derived_field.enabled`** switch them off: those of the mapping are then as fields that the index does not have, and those of a search are refused.

## Differences that stay

- **Types inside an `object`** that its `properties` do not say are taken from the first value among up to 150 documents. OpenSearch picks these at random; Edgewit takes them evenly spread, so that a
  search gives the same answer each time. An aggregation wants the type in `properties`.
- **A name with a dot** is refused. OpenSearch 3.10.1 hangs on one in a mapping and leaves the index red.
- **Queries that look words up find them.** `fuzzy`, `exists`, `match_phrase_prefix`, and `query_string` with `~`, `/regex/` or `*`, find nothing on a derived field in OpenSearch 3.10.1, which looks for
  the words in the index of the shard, where they are not. In Edgewit they find what they ask for.
- **The highlighter `plain` marks a `keyword`** as `unified` does. OpenSearch cuts the value into lower-case words first, so it marks `get` and not `GET`.
- **`derived` inside an object field** is refused. OpenSearch keeps it and never reads it.
- **Switched off means off for aggregations too.** OpenSearch still runs the scripts of a mapping's fields there.

## Consequences

- Scripts run wherever OpenSearch runs them.
