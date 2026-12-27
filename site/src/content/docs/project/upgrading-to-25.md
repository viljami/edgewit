---
title: Upgrading to 25.0
description: Edgewit 25.0 runs rollup jobs as OpenSearch does, and refuses a few of their bodies and searches that OpenSearch refuses too.
---

Edgewit 25.0 gives [rollup jobs](../../guides/rollups/) the schedules, time zones and months of OpenSearch. If you have no rollup jobs, there is nothing to do. Nothing changes on disk: jobs go on, and their targets stay searchable.

## What answers differently

| In a search on a rollup index | 24.x | 25.0 |
|---|---|---|
| `value_count` of a field that has only `avg` | the count | `Could not find a rollup job that can answer this query because [missing value_count aggregation on temperature]` |
| `exists` on a dimension | its documents | `The exists query is currently not supported in rollups` |
| `"fixed_interval": "30m"` on an hourly job | a 400 | buckets of half an hour, with every hour in the first half |
| What the job does not keep | `Rollup job [hourly] does not keep [min] for field [humidity]` | `Could not find a rollup job that can answer this query because [missing field humidity]` |

| In the body of a job | 24.x | 25.0 |
|---|---|---|
| A `terms` before the `date_histogram` | taken | `The first dimension must be a date histogram` |
| `"unit": "Millis"` in the schedule | taken | `Interval unit Millis is not supported, expects [Hours, Seconds, Days, Minutes]` |
| A metric twice for one field | taken | `Cannot have multiple metrics of the same type in a single rollup metric [[Min(), Min()]]` |
| `continuous: true` on an empty source | `started` | `init` until the first document |

`_explain` counts pages as OpenSearch does: as many as had buckets, and one more that had none.

## In a cluster

During a rolling upgrade, jobs with cron schedules, time zones, months, `target_field`, `target_index_settings` or `routing_field` are refused until every node runs 25.0. Older jobs run on.

## What to do

- **Charts that count values:** add `{"value_count": {}}` to the metrics. A job cannot change what it keeps, so make a new one, with a new target.
- **Scripts that create jobs:** put the `date_histogram` first.
