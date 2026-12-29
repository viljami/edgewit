# 0460: Settings under their names of Open Distro

- Date: 2026-12-29

## Context

A cluster that began as Open Distro, and scripts written for it, may still set `opendistro.alerting.*`, `opendistro.index_state_management.*` and
`opendistro.rollup.*`. OpenSearch 3.10.1 knows them all, and a setting of today that is not set has the value of its old name. Edgewit refused them as unknown.

## Decision

- **Eighteen old names work**, those of settings that Edgewit has and that OpenSearch reads: `opendistro.alerting.{action_throttle_max_value,
  alert_history_enabled, alert_history_retention_period, filter_by_backend_roles, input_timeout, monitor.max_monitors}`,
  `opendistro.index_state_management.{enabled, job_interval, restricted_index_pattern, history.*}` (seven, ADR 0461) and `opendistro.rollup.{enabled, search.enabled}`.
- **The name of today wins** when both are set, whichever is transient. With `include_defaults`, a setting whose old name is set shows that value.
- An old name keeps its own entry: it is shown, changed and removed under the name that it was set with.

## Left out

- `opendistro.index_state_management.allow_list` and `.snapshot.deny_list`: OpenSearch takes them and then does not read them. Who sets one means to forbid
  something, so Edgewit refuses them, and the 400 shows that the new name is needed.
- The old names of settings that Edgewit does not have (the scheduler, how the histories of alerting roll over, how often a write is tried again).

## Consequences

Any future setting with an old name gets a line in `cluster_settings/known/old_names.rs`.
