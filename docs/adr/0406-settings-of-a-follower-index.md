# 0406: Settings of a follower index

- Date: 2026-12-27
- Builds on: ADR 0087 (cross-cluster replication), ADR 0089 (auto-follow)

## Context

A follower index got its leader's shards, replicas and refresh interval, and nothing else. `settings` in the body of `_start` and of an
auto-follow rule was passed over, and OpenSearch's `PUT /_plugins/_replication/{index}/_update` was missing. A central cluster could
not say when it copies an index that it wants two replicas of it, and an index whose mappings name an analyzer of its own could not be followed.

## Decision

- **A follower has settings of its own beside the leader's.** They are given in `_start`, in an auto-follow rule for each follower it starts, or
  with `_update`, and kept in `replication.json`.
- **`_update` replaces them.** As in OpenSearch, a setting that the new body leaves out goes back to the leader's value, or to the
  default if a follower does not take it from its leader. The leader is asked only then. `null` sets the default whatever the leader has.
- **The leader's analyzers and similarities come along** when a follower is created, because its mappings name them.
- **What would stop the replay is passed over**, by the plugin's list: `index.blocks.*`, `index.routing.allocation.enable`,
  `index.routing.rebalance.enable`, `index.soft_deletes.retention_lease.period` and `index.write.wait_for_active_shards`.
- **An unknown setting or a bad value in `settings` is a 400**, also in a rule. A rule saved by an older version has no settings and stays as it is.

## Differences that stay

- A change applies before the answer. OpenSearch applies it within a minute.
- A setting that is fixed while an index is open is a 400 in `_update`. OpenSearch closes the follower, changes it and opens it again.
- `number_of_shards` is a 400 everywhere: a follower has its leader's shards.
- Settings that change on the leader after the start do not reach the follower. OpenSearch's plugin looks for them once a minute.

## Consequences

- `PUT /{index}/_settings` on a follower still works and is not undone.
- `_stop` leaves the index with the settings it has.
