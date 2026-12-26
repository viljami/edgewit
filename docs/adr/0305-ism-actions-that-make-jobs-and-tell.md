# 0305. ISM actions that change aliases, place shards, tell people and make jobs

Status: accepted. Spec §5 (Index State Management). Builds on ADR 0016 (ISM), ADR 0152 (its actions on an index), ADR 0194
(notification channels) and ADR 0013 (rollups).

## Context

Policies that people bring from OpenSearch swap an alias when an index turns cold, move its shards to cheaper nodes, tell a
channel, and roll old data up before they delete it. Edgewit refused such a policy as a whole.

## Decision

- **Five more actions:** `alias`, `allocation`, `notification`, `rollup` and `transform`, read, refused and shown as
  OpenSearch 3.10.1 does: 152 actions with its answers, whole and with their places. Steps, messages and
  `action_properties` in `explain` are the plugin's.
- **`alias`** applies its changes to the managed index in one commit, or none of them, with the reader and the rules of
  `POST /_aliases`.
- **`allocation`** sets `index.routing.allocation.{require,include,exclude}.*`. `wait_for` is stored and shown and waits for nothing,
  which is what the plugin does with it.
- **`notification`** sends to a channel of `_plugins/_notifications`, or to an address in the policy (`slack`, `chime`,
  `custom_webhook`), by the code that sends the messages of monitors. The template knows `ctx`, which is what `explain` shows of the
  index.
- **`rollup` and `transform`** make a job that runs once, through the node's own API, and wait on later runs until it has
  finished. The job's id is a hash of the index and the action, so an action that runs again finds its job. A job that failed is started again
  when the action is tried again.
- **Jobs run with the permissions of who wrote the policy.** A rollup may name another source than the managed index. Without the
  user's permissions, the right to write policies would be the right to copy any index.
- **What waits on others goes first,** outside the lock that ISM holds while it changes metadata, as snapshots do (ADR 0073):
  a job changes metadata of its own, and a channel may take a minute not to answer.
- **A policy with one of these actions needs every node of the cluster to know them,** as in ADR 0152.

## Consequences

- `ism.json` keeps the user of a policy, and which job an index waits for. Older entries read as before.
- **Documented divergences.** `username` and `password` of a `custom_webhook` are refused, because a policy is shown to everyone who
  may read it and the plugin sends neither. `routing_field` and `target_index_settings` of a rollup are refused, as Edgewit's rollups have
  neither. `is_hidden: true` for an alias is refused, as everywhere (ADR 0014). An address with an empty `url` is refused when the
  policy is written, not when it is used. An empty alias change and empty `aggregations` are a 400, where OpenSearch fails with a
  `null_pointer_exception`. A transform shows its query and
  aggregations as they were written, as everywhere (ADR 0321), where the plugin adds their defaults. The ids of jobs differ, as the
  plugin hashes its own classes.
