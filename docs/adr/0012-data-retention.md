# 0012. Data retention: `index.data.retention`, a sweep that drops whole segments

Status: accepted (#141, T-141). Spec §4 (settings), §6 `retention.check_interval_secs`, §10.

## Context

Time-series users (Ruuvi Home Lite: 3 years of sensor readings) keep one index per month, create each month's index
before writing to it, and run a job that deletes old months. Amazon OpenSearch Serverless time-series collections
offer a simpler model: one index with the setting `index.data.retention` (a string holding a whole number of days,
`"1"` to `"3650"`), and documents older than that are deleted automatically
(<https://docs.aws.amazon.com/opensearch-service/latest/developerguide/serverless-data-retention.html>). Their
documents' age comes from the index setting `index.timestamp_field`, default `@timestamp`, a top-level `date` field
(<https://docs.aws.amazon.com/opensearch-service/latest/developerguide/serverless-timestamp-field.html>).

Open-source OpenSearch has neither setting: it answers both with `settings_exception` ("unknown setting …"). Its
compatible route is ISM (`_plugins/_ism`) deleting whole indices, which still needs one index per period.

## Decision

- **Accept the two AWS settings as an addition.** `index.data.retention` and `index.timestamp_field` are accepted in
  the create body (and so in index definition files), in the same plain, nested or `index.`-prefixed forms as every
  setting. A client written for open-source OpenSearch never sends them, so nothing it does changes: compatibility
  holds. Every other unknown setting is still refused. Spec §4 lists them as a documented addition.
- **Validation follows AWS.** The retention value must be an integer (`"7"` or `7`) from 1 to 3650; otherwise 400
  `illegal_argument_exception` with AWS's messages, "Data retention must be a valid integer representing days" and
  "Data retention days must be between 1 and 3650". `null` means unset. When retention is set, the timestamp field
  must be mapped as a top-level `date` field in the same body, else 400 `illegal_argument_exception`. That catches a
  typo that would otherwise keep every document forever. Mappings only ever add fields, so the check stays true.
- **Rendering.** `GET /{index}` shows them under `settings.index` as given: `"data": {"retention": "7"}` and
  `"timestamp_field": "…"`, only when set. AWS documents that it stores `"7"` as `7d` but shows no GET response;
  echoing the integer keeps a GET → PUT round trip valid, since `7d` is not a valid value.
- **What expires.** A document expires when its timestamp field holds a value and every value is older than
  `now - retention days`. A document without a value is kept: Edgewit does not reject such documents as AWS's
  NextGen collections do, because that would be a second divergence on the write path for no gain here.
- **How it is deleted: a sweep, not a write.** Every `retention.check_interval_secs` (default 3600, so expiry is at
  most about an hour late; AWS promises nothing tighter, and its lifecycle policies allow 48 hours), Edgewit sweeps
  every index with retention, under the shard lock: commit pending writes, count the expired documents with a
  column scan of the timestamp field, and when there are any, delete them with one tantivy `delete_query` and commit.
  A sweep that finds nothing writes nothing, so an idle index stays idle.
- **Whole segments go for free.** Readings arrive in time order, so old segments hold only old documents. When every
  document of a segment is deleted, tantivy drops the segment at commit (`SegmentManager::remove_empty_segments`),
  without a merge. Partly expired segments keep a delete bitset until a merge, as any delete does.
- **No WAL record, no `_seq_no`.** Expiry is a function of time and the data, so it is idempotent: a crash before the
  sweep's commit loses nothing, and the next sweep deletes the same documents. The commit payload keeps its
  `next_seq_no`. No tombstone is kept, so re-indexing an expired id starts again at `_version` 1, as it would in
  OpenSearch once `index.gc_deletes` (60 s) passed, and expired documents are far older than that.
- **Where it lives.** `IndexSettings` (parse, validate, render), `Store::expire` (count and delete),
  `Shard::expire` (lock, commit, expire, commit), `Engine::expire` (every index with retention, given `now`, so unit
  tests need no clock) in `edgewit-core`; the timer in `edgewit`'s `main`, next to the refresh scheduler.

- **Changing it later (#144).** `PUT /{index}/_settings` sets, lowers or removes (`null`) retention on existing
  indices, with names, lists and wildcards, as AWS documents. It reuses the create body's setting parser, so values
  and errors are the same; the timestamp check runs against each index's own mappings. `timestamp_field` stays fixed
  at creation: changing it would change which documents an index's past sweeps kept, and AWS documents no way to
  change it. Both it and `number_of_shards` get OpenSearch's "Can't update non dynamic settings" error. A new value
  applies from the next sweep.

## Later (own milestones)

- Index templates, when Edgewit has them.
- ~~Measuring range-query speed on one large index against monthly indices.~~ Done in #145: one index is as fast
  as monthly indices for every window measured (`docs/benchmarks.md`).

## Rejected

- **ISM only.** Fully compatible, but it deletes whole indices, so it keeps the one-index-per-period design this
  removes.
- **Ingest time as the age.** Easy, but wrong for back-filled or late data, and AWS uses a document field.
- **Deleting through the write path** (a WAL record and `_seq_no` per expired document): millions of records and
  fsyncs for data that is being thrown away, and nothing to recover that the next sweep would not redo.
- **Dropping only fully expired segments.** Cheaper still, but documents in a mixed segment would outlive the
  retention by an unbounded time when no merge comes. The `delete_query` already costs no more than a column scan.
- **An Edgewit-named setting** (`index.edgewit.retention`): the AWS name is what clients that use retention already
  send.
