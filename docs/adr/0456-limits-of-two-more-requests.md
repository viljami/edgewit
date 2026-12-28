# 0456: Limits of template searches and of the status of snapshots

- Date: 2026-12-28

## Context

Two requests can be small and ask for a lot: `_msearch/template` with thousands of templates, and `_snapshot/{repository}/{snapshots}/_status`, which reads the
files of every shard from the repository. OpenSearch 3.10.1 limits both.

## Decision

- **`search.max_multi_search_template_requests` (1024, from 1)** is the most templates in one request; more are a 400.
- **`snapshot.max_shards_allowed_in_status_api` (200000, from 1)** is the most shards that one status reads: those of all snapshots named, or of the
  indices named in one snapshot. More are a 429 `circuit_breaking_exception`, before anything of a shard is read.
- The defaults, names and error texts are OpenSearch's.

## Left out

`snapshot.max_concurrent_operations`: Edgewit has no count of the snapshot operations that run in a cluster.

## Consequences

A request of more than 1,024 templates worked before and is a 400 now, until the limit is raised.
