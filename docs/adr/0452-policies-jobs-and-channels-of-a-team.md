# 0452: Policies, jobs and channels of a team

- Date: 2026-12-28
- Changes: [ADR 0013](0013-index-rollups.md), [ADR 0016](0016-ism.md), [ADR 0072](0072-snapshot-management.md), [ADR 0194](0194-notifications.md), [ADR 0321](0321-index-transforms.md)

## Context

[ADR 0451](0451-monitors-of-a-team.md) keeps the monitors of teams apart. OpenSearch does the same for index policies, rollups, transforms, snapshot policies and notification channels,
each with its own setting and texts.

## Decision

- **OpenSearch's settings, all off by default:** `plugins.index_management.filter_by_backend_roles` for index policies, rollups and transforms,
  `plugins.snapshot_management.filter_by_backend_roles` for snapshot policies, and `opensearch.notifications.general.filter_by_backend_roles` with
  `…filter_by_backend_roles_access_strategy` for channels. Only channels have a strategy; elsewhere one shared backend role is enough.
- **Everything keeps the backend roles of its writer, also while the setting is off.** Index policies and transforms had them already, in the user they run as. Rollups and
  snapshot policies get `owners` in their files, channels `access`. A file of an older release has none, and what it holds is everybody's.
- **The last writer's backend roles count** for policies and jobs, the first writer's for channels, as in OpenSearch.
- **Lists and explanations leave out** what belongs to others; everything else is a 403.
- **Jobs and messages are not asked.** A policy goes on with its indices, and a monitor may send to a channel of another team, as in OpenSearch.
- `security::teams` in `edgewit` holds what the three plugins share.

## Differences that stay

- Replacing an index policy or a snapshot policy of another team is a 403. OpenSearch 3.10.1 checks this for rollups and transforms, but lets anybody with the permission to write
  policies overwrite those of others, who then lose them.
- `_plugins/_ism/simulate` with the `policy_id` of another team is a 403. OpenSearch simulates it.

As in OpenSearch, `_plugins/_ism/explain?show_policy=true` shows the policy of an index to whoever may read about the index.
