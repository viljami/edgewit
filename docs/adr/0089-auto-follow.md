# 0089. Auto-follow rules

Status: accepted. Spec §5 (`POST`/`DELETE /_plugins/_replication/_autofollow`,
`GET /_plugins/_replication/autofollow_stats`). Milestone 3 of ADR 0087, part 1 (auto-follow); `leader_stats` and
`follower_stats` follow.

## Context

A central cluster following many sites (ADR 0087) should not need a `_start` for every new index a site creates,
such as each day's `logs-*` index. OpenSearch's replication plugin answers this with auto-follow rules: a rule names a
remote cluster and a pattern, and the follower cluster starts a follower for each leader index the pattern matches,
those that exist and those created later.

## Decision

- **Rules are cluster metadata.** `POST /_plugins/_replication/_autofollow` with `leader_alias`, `name` and
  `pattern` (and optionally `follower_index_pattern`, `use_roles`) adds a rule; `DELETE` with `leader_alias` and
  `name` removes it, and answers `acknowledged` also for a rule that does not exist. Rules are kept in
  `autofollow.json` under the data directory, changed on the cluster manager under the metadata lock and published
  like `replication.json`. The body is validated as the plugin validates it, with its messages (`Missing pattern`,
  `Value X must be lowercase`, `Autofollow pattern: X must not start with '_' or '-'`, ...); a rule that exists is
  refused (`Exisiting autofollow replication rule cannot be recreated/updated`, sic); a missing remote cluster is 404.
- **The cluster manager polls.** Every 30 seconds per rule (the plugin's default and minimum
  `fetch_poll_interval`), and at once for a new rule, the manager asks a node of the remote cluster for the indices
  the pattern matches that the rule's user may replicate (`/_cluster_internal/ccr/indices`), and starts a follower for
  each one whose follower index does not exist yet, exactly as `_start` does (the same code). The follower is named
  by `follower_index_pattern` with `{{leader_index}}` replaced, or after the leader.
- **Failures wait an hour.** A leader whose follower failed to start is left alone until an hour has passed (the
  plugin's `retry_poll_interval`), so a refused leader is not asked again every poll.
- **Stats live with the manager.** `GET /_plugins/_replication/autofollow_stats` is answered by the manager from
  memory: totals of started and failed followers, failed leader calls and failed indices, then each rule with its
  `last_execution_time`. A new manager starts counting again, as a plugin task moved to another node does.
- **Security.** Adding or removing a rule needs `cluster:admin/plugins/replication/autofollow/update`, the stats
  `indices:admin/plugins/replication/autofollow/stats`. The leader lists only the indices the rule's user may read
  with `indices:data/read/plugins/replication/changes`.

## Consequences

- A site's new indices reach the central cluster without anyone starting them.
- Removing a rule leaves its followers replicating; `_stop` ends each one.
- `settings` in a rule, like in `_start`, is not applied to the followers (until ADR 0406); the plugin's limit on how many followers
  bootstrap at once is not applied either (each follower is started at once and caught up by the replay loop).
- The poll interval and retry interval are fixed at the plugin's defaults; their cluster settings are not offered.
