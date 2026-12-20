# 0072. Snapshot management

Status: accepted. Spec §5 (snapshot management). Builds on ADR 0016 (ISM), 0025 (snapshots) and 0066 (background
snapshots). Milestone C11 ("snapshot policies") of the clustering plan.

## Context

OpenSearch's index-management plugin schedules snapshots with snapshot management (SM) policies,
`_plugins/_sm/policies`: a creation schedule takes snapshots named `<policy>-<date>-<random>`, tagged with the
policy in their user metadata, and a deletion schedule removes the policy's snapshots older than `max_age` or beyond
`max_count`, keeping `min_count`. Each workflow is a small state machine whose state `_explain` shows. Edgewit has
ISM and rollups as the same plugin's other parts, kept in files and run by the cluster manager.

## Decision

- **Policies live in `sm.json`**, beside `ism.json` and `rollups.json`, with the same `_seq_no`/`_version`
  bookkeeping, and are published to the cluster like them. The API runs on the cluster manager.
- **Parsing follows the plugin's model**: its refusals and their order, the deletion schedule defaulting to the
  creation schedule, the policy name rules, and the rendered `sm_policy` with its one-minute job interval.
- **Schedules are Unix cron expressions** in a time zone, parsed by Edgewit's own small parser (five fields, ranges,
  steps, lists, month and day names, Vixie's either-day rule), or job scheduler intervals. jiff's bundled time zone
  database resolves the zones.
- **Metadata starts with the policy**: each workflow waits in `CREATION_START` or `DELETION_START` for its next
  trigger time. OpenSearch writes it on the first job run instead.
- Snapshots get the user `metadata` the plugin tags them with, and accept their flags as strings, as the plugin
  sends them (3.31.0).
- **Policies run through the node's own snapshot API** (3.33.0): every 10 seconds, on a single node or on the cluster
  manager, each workflow takes one step of its state machine (`sm::run::step`, pure but for the snapshot calls). A
  creation starts its snapshot without waiting and follows it to its end on later steps; a deletion lists the
  repository and deletes the policy's finished snapshots its condition no longer keeps. A failed start is retried a
  minute later, three times, as the plugin's one-minute job does. The manager publishes `sm.json` after a step changed
  it; a step's metadata is kept only if the policy was not changed meanwhile.

## Consequences

- Dashboards' snapshot policies page and scripts that create SM policies work against Edgewit.
- Notifications are kept in the policy but not sent: Edgewit has no notifications plugin.
