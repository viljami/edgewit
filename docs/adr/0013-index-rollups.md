# 0013. Index rollups: OpenSearch's `_plugins/_rollup` jobs, run in-process, searched through a rewrite

Status: accepted (#142, T-142). Spec §4 (`plugins.rollup_index`), §5 (rollup endpoints), §10.

## Context

Ruuvi Home Lite stores every reading (about 490 million a year) and shows week, month and year views. A year view
on raw readings takes about a minute, so its backend keeps its own hourly rollup index: it recomputes dirty hours,
reconciles counts at startup and weights averages by counts. OpenSearch's answer is Index Rollups, part of the
index-management plugin that ships with the OpenSearch distribution
(<https://docs.opensearch.org/3.10/im-plugin/index-rollups/index/>): a job summarises a source index into a target
index, one document per bucket of its dimensions, and a search on the target index with `size: 0` is rewritten to
read those documents, so a client asks the rollup index the same aggregation it would ask the source. A
`continuous` job keeps rolling up each window once it has closed.

The job API (`PUT`, `GET`, `DELETE /_plugins/_rollup/jobs/{id}`, `_start`, `_stop`, `_explain`, and the list) and
the search behaviour are what Edgewit must match; the 3.10.1 oracle is the reference, probed with the same tests as
Edgewit (`compat/rollup_api.rs`).

## Decision

- **The job API as OpenSearch answers it.** Bodies, defaults and rendering follow the oracle: `rollup_id`,
  `schema_version` 31, `schedule.interval` with `schedule_delay` 0, dimensions with `target_field` and `timezone`
  `"UTC"`, `metadata_id` null until the first run, `_index` `.opendistro-ism-config` on delete. Validation uses
  the plugin's messages ("Your source and target index cannot be the same", "Page size must be between 1 and
  10,000", "Must specify precisely one date histogram dimension", "No enum constant
  java.time.temporal.ChronoUnit.X", …), all 400 `illegal_argument_exception`. A missing job is 404
  `status_exception` ("Rollup not found", or "Rollup {id} is not found" on delete), a new `ErrorKind`. `_explain`
  answers `null` for an unknown id and shows `continuous.next_window_start_time`/`end_time` once a continuous job
  has run. Versions count rewrites of the job document as the oracle does: every `_stop`, a `_start` of a stopped
  job, the first run (it writes `metadata_id`), a run that disables the job, and the delete.
- **Jobs live in `<data_dir>/rollups.json`,** written with the catalog's atomic replace (tmp file, fsync, rename,
  fsync the directory), now shared as `atomic_file::write`. A job is small and changes rarely, so one file holding
  every job and its state is enough. It is loaded during recovery; until then the API answers the recovery error,
  as document APIs do. An acknowledged create, start, stop or delete survives `kill -9`.
- **Runs happen in-process.** A scheduler in `edgewit`'s `main` ticks every second and runs each enabled job whose
  next time (`start_time` plus a whole number of periods) has come, on a blocking thread. A run reads the source a
  page at a time: `page_size` date buckets, with the other dimensions nested as `terms` or `histogram` aggregations
  below, and every metric as `min`, `max`, `sum` and `value_count` columns. Each bucket becomes one target document
  whose `_id` is the job id and a hash of the bucket's keys, written with `_bulk` and `refresh=true`, so running a
  window again replaces its documents instead of adding more. A job that is not `continuous` rolls up everything
  once, then is disabled (`finished`). A continuous job rolls up whole buckets that ended at least `delay` ago and
  remembers the next window.
- **The target index.** Created on the first run with a strict mapping: `<field>.date_histogram` as `date`,
  `<field>.terms` with the source field's type, `<field>.histogram` and every metric as `double`,
  `<field>.value_count` as `long`, `<field>.avg.sum`/`.value_count` for averages, and `rollup._id`,
  `rollup._doc_count`, `rollup._schema_version`. The setting `plugins.rollup_index: "true"` marks it, as in
  OpenSearch. An existing target without that setting fails the run.
- **Searching a rollup index.** `_search` on rollup targets goes through `rollup::search`: the size must be 0
  (OpenSearch's message, with -1 when no size was sent); `match_all`, `bool`, `range`, `term`, `terms` and
  `exists` on dimensions are rewritten to the rollup paths; `terms`, `date_histogram` (fixed or calendar, a multiple
  of the job's interval) and `histogram` get a hidden sum of `rollup._doc_count` for their counts, and `terms` are
  re-sorted by those counts, cut to `size` and given `sum_other_doc_count`; `min`, `max` and `sum` read their
  columns, `value_count` sums its column, and `avg` divides the summed sums by the summed counts. Anything else
  is refused with the plugin's message, such as "The percentiles aggregation is not currently supported in
  rollups". The refusals are shard failures (400 `search_phase_execution_exception` with the reason in
  `root_cause`), as on the oracle. The answer is put back in the source's shape and matches a search on the
  source, which the unit and compat tests check bucket by bucket.

## Documented divergences

- **Metrics are `double`.** OpenSearch keeps rolled-up `min`, `max` and `sum` as `float`, so 29.8 comes back as
  29.799999237060547; Edgewit returns 29.8, as the source search does.
- **No job updates.** OpenSearch answers `PUT` with `if_seq_no`/`if_primary_term` on an existing job with a
  `null_pointer_exception` on 3.10.1; Edgewit refuses any `PUT` on an existing id with the 409
  `version_conflict_engine_exception` it gives without those parameters. Delete and create instead.
- **Fewer job shapes.** Only an `interval` schedule (no `cron`), dimensions in UTC only, and calendar intervals of
  a fixed length (minute to week; no month, quarter or year). Each is refused with a 400 that names Edgewit.
- **A failed run disables the job** with status `failed` and the reason in `_explain`; `_start` retries it.
- **Searching rollup and plain indices together** fails the whole search with "Not all indices have rollup job".
  OpenSearch answers 200 with that as a shard failure and the plain index's hits.
- **`avg` and `value_count` under a `date_histogram` work.** On a one-segment rollup index, the oracle fails
  them with a `null_pointer_exception` in its reduce scripts; the compat tests avoid that combination and the
  unit tests cover it.
- **No job index.** Before the first job is ever created, OpenSearch has no `.opendistro-ism-config` index and
  answers a missing job with 404 `index_not_found_exception` for it; Edgewit always answers `status_exception`.
- **No mapping `_meta`.** OpenSearch records the job in the target mapping's `_meta.rollups`; Edgewit keeps it in
  `rollups.json`, and `GET /{target}/_mapping` shows no `_meta`.

## Where it lives

`edgewit-core::rollup` (job parse and render), `rollup::jobs` (the registry and its file), `rollup::run` (one
run), `rollup::search` (the rewrite), `Engine::run_rollups` (due jobs, given `now`, so tests need no clock);
`crates/edgewit::rollups` (the handlers), the scheduler in `main`, and the rollup branch in `search::run_search`.

## Rejected

- **A separate process or an Edgewit-only API for rollups.** The point is that a client written for OpenSearch
  keeps working, and the job runs where the data is.
- **Storing jobs as documents of a hidden `.opendistro-ism-config` index.** It would show up in index listings and
  wildcards and need special cases everywhere; a file of its own is simpler and as durable.
- **Rewriting answers inside the aggregation engine.** The rewrite is a request and response transform around the
  normal search, so the engine stays unaware of rollups.
- **Materialized views** (OpenSearch's SQL plugin with Spark over external data): a different feature, not what
  #142 asks for.
