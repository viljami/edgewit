---
title: Upgrading to 34.0
description: In Edgewit 34.0, _delete_by_query, _update_by_query and _reindex obey their whole search body, and max_docs holds for the whole cluster.
---

Edgewit 34.0 changes which documents `_delete_by_query`, `_update_by_query` and `_reindex` take. Nothing changes on disk, and in a cluster the nodes can be upgraded one by one.

## Before you upgrade: jobs with `max_docs`

Older versions ignored two things that decide what is deleted:

| A request with | Before | Since 34.0 |
|---|---|---|
| `sort` in the body and `max_docs` | took any `max_docs` documents | takes the first ones of the order |
| `max_docs`, in a cluster | each data node took up to `max_docs` | all nodes together take up to `max_docs` |

If a job of yours deletes "the oldest 1,000" this way, stop it until every node runs 34.0. While an older node is in the cluster, `max_docs` with a `sort` is a 400, and without one it still counts for each node.

## Bodies with more than a query

These parts were ignored, and now count as in OpenSearch: `slice`, `min_score`, `post_filter`, `terminate_after`, `timeout`, and `size` as the size of a batch. The same holds for the `source` of `_reindex`, which refused them before.

These are refused, as in OpenSearch:

- `from`, `stored_fields`, `rescore`, `collapse`, `search_after`, `pit` and a `track_total_hits` other than `true`;
- `size: 0`, and `_source: false` in `_reindex`;
- a `slice` in the body beside `slices` in the URL, and a `max_docs` below `slices`.

## Rollup jobs that read another job's summaries

The buckets of such a job must be filled by those it reads: `1d` out of `1h` works, `90m` out of `1h` and `1h` out of `1h` do not. Before, an uneven job gave wrong sums. Since 34.0 its next run ends as `failed`, with the reason in `_explain`; what it wrote stays. Look at your jobs on rollup indices, and [choose wider buckets](../../guides/rollups/#the-job).

## `ignore_above` on other types

A new index or a template may have `ignore_above` on `keyword` and `wildcard` fields only, as in OpenSearch. On a `text`, a number, a date, `ip`, `boolean` or `geo_point` it had been taken and had changed nothing. Remove it from your index templates before you upgrade: a stored template that has it would refuse the next index. Existing indices work on.

## Settings

`cluster.info.update.interval` must be at least `10s`. A shorter one that is already set stays.
