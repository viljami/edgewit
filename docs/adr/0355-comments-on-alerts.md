# 0355. Comments on alerts

Status: accepted. Spec §5 (`_plugins/_alerting`). Extends ADR 0195.

## Context

An alert says what is wrong. What somebody already tried about it is in a chat, or nowhere. OpenSearch has comments on alerts since 2.17,
on by default in 3.10.1, and Dashboards shows them beside the alert.

## Decision

**A comment is a document of its own,** in `.opensearch-alerting-comments-history-<year>.<month>.01-1`, with the id of its alert. The alert may
be open or over, and of a monitor or a workflow. The indices are hidden, and deleted by the month like those of alerts and findings, 60 days
after the month ends.

**A comment belongs to its author.** With security on, others get a 403 for changing or deleting it, unless they have the role `all_access`. The
answers show only the name of the author. Comments from before security was turned on are open to everybody who may write comments.

**Messages can show the newest comments** as `comments` of an alert: `ctx.alert`, and the alerts of a bucket-level trigger. A run reads them once
for all its open alerts, when it has an action that might tell.

**Four settings are OpenSearch's,** with its defaults: `plugins.alerting.comments_enabled`, `max_comment_character_length`,
`max_comments_per_alert` and `max_comments_per_notification`.

**Two comments at once are written one after the other** when they are on the same alert, so the limit holds. This is per node; two nodes can
go over it by one.

## Differences from OpenSearch

- Until [ADR 0463](0463-histories-of-alerting-that-roll-over.md), the settings `comments_history_*` were unknown: Edgewit had one index for each month.
- `content` that is a number is a 400. OpenSearch answers a 500 with a `class_cast_exception`.
- Whoever may search comments finds those on all alerts, unless `filter_by_backend_roles` is on ([ADR 0451](0451-monitors-of-a-team.md)).
- A search with a `_source` filter answers what the filter leaves.

## Alternatives

- **A list inside the alert.** One document less to read, but a run rewrites the alert while somebody comments on it, and one of the two would
  be lost.
