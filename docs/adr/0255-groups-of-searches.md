# 0255. Groups of searches

Status: accepted. Spec §4.

## Context

OpenSearch counts a search in the groups that its `stats` names, and `_stats` shows the counts for `groups`. Edgewit refused `stats` in the body, and accepted `stats` and `groups` in the URL without reading them.

## Decision

- Each shard keeps the searches and their time for each group (`shard::counters::groups`), beside its other counters. A name given twice counts twice, as in OpenSearch.
- `groups` of `_stats` and `_nodes/stats` takes names, `*` patterns or `_all`.
- `stats` in the URL replaces the body's. It goes into the body, so that every node of a cluster counts its shards.

## Where Edgewit differs

- A shard counts 1,000 groups and leaves out the names after them, so that a new name in each search does not fill the memory. OpenSearch has no limit.
- An empty name between two commas of the URL's `stats` is left out.
- While a cluster is upgraded, a node of 19.0 or older refuses a search with groups for its shards.
