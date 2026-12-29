# 0152. ISM actions that change the index

Status: accepted. Spec §5 (Index State Management). Builds on ADR 0016 (ISM), ADR 0073 (its snapshot action), ADR 0150
(index blocks) and ADR 0035 (`_forcemerge`).

## Context

ISM policies in OpenSearch move an index from hot to cold: they stop its writes, merge its segments, take away replicas
and close it. Edgewit ran `rollover`, `delete` and `snapshot` and refused policies with any other action.

## Decision

- **Seven more actions:** `read_only`, `read_write`, `force_merge`, `replica_count`, `index_priority`, `close` and `open`,
  parsed, refused and shown as OpenSearch 3.10.1 does, with its step names and messages in `explain`.
- **An action does what the index API of its name does**, inside the engine. A block of the index and
  `cluster.max_shards_per_node` refuse it as they refuse a request, and the reason is the step's `cause`. In a cluster the
  manager holds the metadata lock while ISM runs and publishes the change afterwards, so a request to its own API would
  wait for itself.
- **`read_only` sets `index.blocks.write`**, as the plugin does. A `read_only` block would refuse the actions after it.
- **A force merge runs in the background, through the node's own API**, so every copy on every node is merged and the
  other indices take their steps meanwhile. ISM keeps in memory which merges it started and how they ended. Where nothing
  is known of a merge, because the node restarted or another one became manager, the waiting step asks for it again:
  merging a merged shard changes nothing.
- **A closed index stays managed**, so a later action or state can open it. A transition that needs its size or number of
  documents fails, as in the plugin.
- **An action's `timeout` counts.** It was stored and shown, and nothing more. An action that goes on for longer now fails
  with "Action timed out".
- **A policy with one of these actions needs every node of the cluster to know them.** An older node could not read
  `ism.json`, and with it none of the other policies.

## Consequences

- Policies from OpenSearch that warm, shrink replicas and close run unchanged. `allocation`, `shrink`, `alias`,
  `notification`, `rollup`, `transform`, `search_only`, `stop_replication` and `convert_index_to_remote` are still refused
  when the policy is stored.
- **Divergences:** the plugin decides that a merge has ended by counting segments and gives up after 12 hours; Edgewit
  asks the merge itself, and a merge that fails says why. A parse error of an action has no `line` and `col`. A failed step
  is tried again on the next run, without the policy's backoff (until ADR 0462).
- `explain` shows a failed action under `action`, and `retry_info` stays at zero, as OpenSearch shows it.
