# 0461: A history of what index policies did

- Date: 2026-12-29

## Context

`_plugins/_ism/explain` shows where an index is now. Which step it took last night, why the third try of a snapshot failed, or when an index was deleted, it
cannot say: the entry of a deleted index is gone. OpenSearch 3.10.1 keeps each step as a document in `.opendistro-ism-managed-index-history-*`, with seven
settings for how long.

## Decision

- **The same indices, alias, mapping and documents.** A search or a dashboard written for OpenSearch's history reads Edgewit's. The mapping is compared with one
  that OpenSearch answered, and the tests expect the steps that OpenSearch kept for the same policies.
- **What counts as a step** is what counts there: every change of an index's entry but the ones that only wait for a condition. The last one is the deletion
  of the index.
- **The node that runs the policies writes them** at the end of the run, with one `_bulk` through its own API. A history that cannot be written is a line in the
  log; it stops no policy. That is also what comes of `number_of_shards: 0`, which the settings take as OpenSearch's do.
- **Rollover and retention** run at the start and then every `rollover_check_period`, on the cluster manager. The name of an index has its day, so there is at
  most one new index a day, as in OpenSearch.
- **On by default**, as there. A policy with three steps leaves about four small documents for each index in 30 days.
- **The old names** `opendistro.index_state_management.history.*` work too (ADR 0460).

## Corrected on the way

`_plugins/_ism/explain` shows the same entry, and the comparison found three differences, now gone:

- `last_retry_time` was always 0. It is when an action was last found to need another try.
- An action that failed for good showed one more consumed retry than its policy allows.
- A finished policy still showed its last state, action and message. It shows `policy_completed` alone, and `enabled` is `false` for one that finished or failed.

## Divergences

- **Replicas:** the indices get `number_of_replicas`, but no more than there are other nodes to hold them. With OpenSearch's default of 1, the first step of a
  policy would turn a single node yellow.
- When the index of the day is there already, the rollover waits for the next check. OpenSearch tries it and logs an error.

## Consequences

Nodes that run index policies get a hidden index. `plugins.index_state_management.history.enabled: false` stops it, and the next check deletes what is older
than `rollover_retention_period`.
