# 0505: What ingest pipelines and scripts did

- Date: 2026-12-30
- Extends: [ADR 0042](0042-ingest-pipelines.md) and [ADR 0486](0486-scripts.md)

## Context

A pipeline that fails for one document in a thousand, or a script text that is new in every request, costs time and shows nowhere. OpenSearch counts both in `_nodes/stats`; Edgewit left `ingest`, `script`,
`script_cache` and `http` out.

## Decision

- **A processor owns its counter.** Pipelines are parsed once and shared, so the counters are part of them: three atomic numbers each.
- **What ran is collected, and counted when the document is done.** A pipeline that asks a model runs again with the answer; the runs before are thrown away, and their counts with them. So `current` is always 0.
- **Counters outlive a change.** A pipeline that is stored again, by a client or by another node of the cluster, takes the counters of the one before it: its own always, and those of its processors when there are as many
  as before, each where the type is the same. That is OpenSearch's rule.
- **`_simulate` counts** as in OpenSearch, which adds it to a pipeline and not to `total`. With `verbose=true` it counts only the pipelines that the simulated one runs.
- **Scripts are counted by context** where they are compiled. A script that is found ready is not compiled.
- **`cluster_manager_throttling` is all zeros:** Edgewit does not throttle changes of the metadata.

## Differences that stay

- `compilation_limit_triggered` is always 0: Edgewit has no limit on compilations ([ADR 0486](0486-scripts.md)).
- `script_cache` lists the contexts that Edgewit has. Search templates are not counted.
- When a pipeline fails for a document, its final pipeline does not run. OpenSearch 3.10.1 runs and counts it, then refuses the document.
- Still left out are `jvm`, `transport`, `discovery`, `task_cancellation`, `shard_indexing_pressure`, `segment_replication_backpressure`, `repositories`, `caches`, `remote_store` and `native_memory`.

## Consequences

Counting costs two readings of the clock and one entry in a list for each processor. The counts start at 0 when the server starts, and each node of a cluster has its own.
