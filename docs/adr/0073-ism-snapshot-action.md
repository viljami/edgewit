# 0073. ISM snapshot action

Status: accepted. Spec §5 (Index State Management). Builds on ADR 0016 (ISM) and 0072 (snapshot management).
Milestone C11 ("snapshot policies") of the clustering plan.

## Context

ISM policies in OpenSearch can back an index up before they delete or shrink it: the `snapshot` action takes a
snapshot of the managed index in a repository. Its two steps, `attempt_snapshot` and `wait_for_snapshot`, start the
snapshot without waiting and then check on later runs whether the repository lists it as finished. Edgewit refused
the action with 400, so such policies could not be loaded at all.

## Decision

- **The action is parsed as the plugin parses it**: `repository` and `snapshot`, both required, with its messages.
- **The name is the plugin's**: the `snapshot` template rendered as mustache with `ctx.index` and `ctx.indexUuid`
  (Edgewit's ingest mustache renderer), the index's name when it renders empty, then `-` and the UTC time as
  `yyyy.MM.dd-HH:mm:ss.SSS`. It is kept as the action's `action_properties.snapshot_name`, as `explain` shows it.
- **Snapshots go through the node's own API**, the same `Snapshots` adapter as snapshot management (ADR 0072): the
  body names the index alone, without the global state, with the plugin's user metadata `snapshot_created`. On a
  single node ISM runs through its own router; in a cluster the manager runs it through the coordinating API, so
  every data node writes its primaries.
- **An action ends with its last step.** The runner moved to the next action as soon as a step completed; it now
  waits for the action's last step, and a state whose transitions are being checked no longer runs its last action
  again.
- **A silent repository holds up nothing else (7.10.0).** A store may take minutes not to answer. In a cluster, a run
  takes its snapshots before it holds the manager's metadata lock, so other changes to indices, mappings and templates
  go on meanwhile. What a snapshot step did is kept unless the index's policy changed during it.
- A failed step counts against the action's `retry.count` like a failed rollover; the next run tries the same step
  again.

## Consequences

- Policies that snapshot an index before deleting it run on Edgewit.
- The plugin's repository deny list works since [ADR 0448](0448-settings-of-alerting-policies-rollups-and-notifications.md). Every
  failed start counts against `retry.count`, where the plugin waits without counting when another snapshot is running.
