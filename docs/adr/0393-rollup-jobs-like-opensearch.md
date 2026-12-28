# 0393: Rollup jobs like OpenSearch's

- Date: 2026-12-27
- Changes: [ADR 0013](0013-index-rollups.md)

## Context

The first rollup jobs did what one application needed: dates in UTC, buckets of a fixed length, an interval schedule. A
job by month, in the time zone of its readers, or at night by a cron expression was refused, and so was every change of a
job. The run walked through windows of time and asked for each window's buckets, which made a source with long gaps slow.
A search read the answer of a rewritten request and put it together again, which only one node of a cluster could do.

## Decision

- **A job has what OpenSearch 3.10.1 gives it:** cron schedules, `target_index_settings`, `routing_field`,
  `target_field`, every calendar interval, time zones, and a new version by `if_seq_no` and `if_primary_term`. Bodies are
  held against 300 answers of OpenSearch.
- **A run pages through a `composite` aggregation,** with `missing_bucket`, as OpenSearch does. Gaps cost nothing, and
  the counts of pages, documents and summaries in `_explain` are OpenSearch's.
- **The target knows its jobs.** Its mapping has them in `_meta.rollups`, so that a search still finds its way when the
  job is deleted, several jobs can share a target, and a target can be the source of the next job. A target from an older
  release has no `_meta`: the jobs that write to it are asked instead.
- **A search is rewritten once and then runs like any other,** on every node of a cluster. Hidden sums of
  `rollup._doc_count` ride along and become the counts when the shards' answers are put together, before buckets are
  ordered and cut. Of several jobs the one with the widest buckets answers.
- **Texts name fields too.** `query_string` is read for the fields it names. Words without a field are refused: the
  target cannot tell which fields the source has.

## Differences that stay

- `min`, `max` and `sum` are kept as `double`; OpenSearch keeps `float`, and gives 29.799999237060547 for 29.8.
- The documents have their count in `rollup._doc_count`; OpenSearch has it in `_doc_count` as well.
- A document with two dates in one bucket counts once; in OpenSearch 3.10.1 it counts twice.
- The metric `cardinality` is refused: its sketches need a stored form of their own (added by ADR 0394).
- A rollup index and an ordinary one in the same search are refused; OpenSearch answers with a failed shard.
- `avg` can order a `terms`, where OpenSearch fails with a 500. A few bodies that OpenSearch answers with a 500, such as
  an unknown time zone, are a 400.
- ISM refuses `target_index_settings` that no index can have when the policy is saved; OpenSearch fails the action later.
- `plugins.rollup.search.search_source_indices` is an unknown setting (`search_all_jobs` works since [ADR 0448](0448-settings-of-alerting-policies-rollups-and-notifications.md)).

## Consequences

- Searches and bodies that OpenSearch refuses are refused now, which makes this a major release: `exists` on a dimension,
  `value_count` of a field that has only `avg`, a schedule in milliseconds, dates that are not the first dimension.
- Jobs and targets from before stay as they are, and older nodes read plain jobs. A job that uses something new needs
  every node of the cluster on release 25.
- Summaries of dates, words and numbers keep their ids, so a continuous job of an older release goes on replacing its
  own instead of adding to them.
