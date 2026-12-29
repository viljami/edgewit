---
title: Rollups
description: Keep one summary for each hour, day or month instead of every reading, and go on asking the same aggregations, with OpenSearch's rollup API.
---

A sensor that reports every minute writes half a million readings a year. A chart of that year needs 365 points. A rollup
job reads an index and writes one summary for each bucket of time and each sensor: how many readings there were, and
their minimum, maximum, sum and average. Searches on the summaries are written as if the readings were still there.

The API is that of [OpenSearch's index rollups](https://docs.opensearch.org/3.10/im-plugin/index-rollups/index/). Cron
schedules, months, time zones, changes of a job and searches on every node came with 25.0.0.

## Try it first

```bash
curl -X POST 'localhost:9200/readings/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {}}
{"at": "2026-12-01T08:10:00Z", "sensor": "attic", "temperature": 18.5}
{"index": {}}
{"at": "2026-12-01T08:40:00Z", "sensor": "attic", "temperature": 19.5}
{"index": {}}
{"at": "2026-12-01T09:05:00Z", "sensor": "attic", "temperature": 21}
{"index": {}}
{"at": "2026-12-01T09:20:00Z", "sensor": "cellar", "temperature": 11}
'
curl -X PUT localhost:9200/_plugins/_rollup/jobs/hourly -H 'content-type: application/json' -d '{"rollup": {
  "description": "Every sensor by the hour",
  "source_index": "readings",
  "target_index": "readings-hourly",
  "schedule": {"interval": {"period": 1, "unit": "Minutes"}},
  "page_size": 1000,
  "dimensions": [
    {"date_histogram": {"source_field": "at", "fixed_interval": "1h"}},
    {"terms": {"source_field": "sensor.keyword"}}
  ],
  "metrics": [
    {"source_field": "temperature", "metrics": [{"min": {}}, {"max": {}}, {"avg": {}}]}
  ]
}}'
```

The job runs a minute later, writes three summaries to `readings-hourly`, and turns itself off. With `"continuous": true`
it stays on, and sums up each hour once it is over.

Now ask for the average of each day, in the words of the readings:

```bash
curl -X POST localhost:9200/readings-hourly/_search -H 'content-type: application/json' -d '{
  "size": 0,
  "aggs": {"days": {
    "date_histogram": {"field": "at", "calendar_interval": "1d"},
    "aggs": {"mean": {"avg": {"field": "temperature"}}}
  }}
}'
```

```json
{"days": {"buckets": [
  {"key_as_string": "2026-12-01T00:00:00.000Z", "key": 1796083200000, "doc_count": 4, "mean": {"value": 17.5}}
]}}
```

`doc_count` counts readings, and the average weighs each hour by how many it had.

## What it saves

50 sensors that report temperature and humidity every minute for a week:

| | Documents | On disk |
|---|---|---|
| `readings` | 504,000 | 18.2 MB |
| `readings-hourly` | 8,400 | 1.6 MB |

The hourly index answers "average temperature and highest humidity of each sensor for each day" with the same numbers.
Once it is there, let the readings go: a [policy](../ingestion/#move-summarize-and-tell) can make the rollup and then
delete the index.

## The job

| Field | What it says |
|---|---|
| `source_index` | The index to read. Wildcards and commas work. It may be the target of another job: hours become days |
| `target_index` | The index to write. It is created if it is not there. `{{ctx.source_index}}-hourly` puts the name of the source in it |
| `dimensions` | What to group by: first a `date_histogram`, then any `terms` and `histogram` |
| `metrics` | What to keep of each number: `min`, `max`, `sum`, `avg` and `value_count`; or of any field, [`cardinality`](#count-each-visitor-once) |
| `schedule` | When to run: an `interval`, or a `cron` expression with a `timezone` |
| `page_size` | How many summaries to compute at once, up to 10,000. Take fewer on a small machine |
| `continuous` | Whether to go on after the first run. `false` without it |
| `delay` | How many milliseconds a continuous job waits after an hour is over, for readings that come late |
| `target_index_settings` | Settings of the new index, such as `{"index.number_of_shards": 2}` |
| `routing_field` | The field of one of the `terms`, whose value routes the summaries |

A dimension has a `source_field`, and a `target_field` if the target is to call it something else. The dates have a
`fixed_interval` such as `90m`, or a `calendar_interval` such as `1M`, and a `timezone`:

```json
{"date_histogram": {"source_field": "at", "calendar_interval": "1M", "timezone": "Europe/Helsinki"}}
```

Months, days and hours of such a job begin when they do in Helsinki, also when the clocks change.

Choose the buckets with care: a job cannot answer for less than one of them. Asked for half hours, an hourly job puts
everything in the first half.

A job that reads the target of another needs wider buckets that the narrower ones fill:

| From | To | |
|---|---|---|
| `1h` | `2h`, `1d`, `1w` | Works |
| `1h`, `1d` | `1M`, `1q`, `1y` | Works. OpenSearch refuses it, because it counts a month as 30.44 days |
| `1M` | `1q`, `1y` | Works |
| `1h` | `90m` | Refused: half an hour would have to come out of the hour (34.0.0) |
| `1d` | `1d`, `24h`, `1h` | Refused: not wider (34.0.0) |

The state of a refused job is `failed`:

```text
Target interval [90m] must be an exact multiple of source interval [1h]
```

## Search a rollup index

`size` must be 0, because the readings are not there.

- **Aggregations:** `terms`, `histogram` and `date_histogram` on the dimensions; `min`, `max`, `sum`, `avg`,
  `value_count` and `cardinality` on what the job keeps. [Pipeline aggregations](../aggregations/) such as `max_bucket` and `derivative`
  work on top.
- **Queries:** `term` and `terms` on a `terms` dimension, `range` on any dimension, `match_phrase`, and `query_string`
  that names its fields, such as `sensor.keyword:attic`. Combine them with `bool`, `boosting`, `dis_max` and `constant_score`.

What the job did not keep is named:

```text
Could not find a rollup job that can answer this query because [missing max aggregation on humidity]
```

Several jobs may write to the same target, such as one by hour and one by day. The one with the widest buckets that
can answer does. Send a query with such searches, if only `match_all`: without one, OpenSearch and Edgewit read the
summaries of every job.

## Count each visitor once

Visitors of the hours do not add up to those of the day: who came at eight and at nine is one visitor. The metric
`cardinality` (25.1.0) keeps a sketch of who was there, a HyperLogLog++, and sketches can be put together:

```json
"metrics": [{"source_field": "visitor", "metrics": [{"cardinality": {"precision_threshold": 1000}}]}]
```

Ask as you would ask the readings, for any stretch of time:

```json
{"size": 0, "aggs": {"visitors": {"cardinality": {"field": "visitor"}}}}
```

The answer is what a `cardinality` with the same `precision_threshold` over the readings says. The threshold also sets
the size of each summary:

| `precision_threshold` | Exact up to | Typical error past it | A sketch takes at most |
|---|---|---|---|
| 100 | 192 values | 3.3% | 1 KB |
| 1,000 | 1,536 | 1.1% | 8 KB |
| 3,000, the default | 3,072 | 0.8% | 16 KB |

Choose it once. A daily job that reads the target of an hourly one needs the same threshold, and a job's metrics cannot
change.

The target keeps the sketch in `visitor.hll`, a field of the type `hll`. You can write such a field yourself, with
`{"type": "hll", "precision": 13}` in the mapping and sketches in Base64 from another index of the same precision. Only
`cardinality` makes sense of it.

## See how far it is

`GET /_plugins/_rollup/jobs/hourly/_explain` shows the state and the counts, and for a continuous job the hour that comes
next:

```json
{"hourly": {
  "metadata_id": "AaKxQOPALowSDRuHl06J",
  "rollup_metadata": {
    "rollup_id": "hourly",
    "status": "finished",
    "failure_reason": null,
    "last_updated_time": 1798270149688,
    "stats": {
      "pages_processed": 2, "documents_processed": 4, "rollups_indexed": 3,
      "index_time_in_millis": 18, "search_time_in_millis": 7
    }
  }
}}
```

A run that fails says why in `failure_reason` and turns the job off. Correct the cause, then start it again.

| Request | What it does |
|---|---|
| `GET /_plugins/_rollup/jobs` | Lists jobs: `search`, `from`, `size`, `sortField` and `sortDirection` |
| `POST /_plugins/_rollup/jobs/{id}/_start` | Turns it on. One that finished goes over the whole source again, and replaces its summaries |
| `POST /_plugins/_rollup/jobs/{id}/_stop` | Turns it off |
| `PUT /_plugins/_rollup/jobs/{id}?if_seq_no=…&if_primary_term=1` | Changes the schedule, the description, `page_size`, `delay` or `enabled`. What the summaries depend on cannot change |
| `DELETE /_plugins/_rollup/jobs/{id}` | Deletes the job. Its target stays, and can still be searched |

A changed job starts from the beginning unless the body has the `metadata_id` that `GET` shows.

## Rollup or transform?

Take a rollup for measurements over time. Take a [transform](../transforms/) for documents about things, such as one for
each customer with what they spent: its target is a plain index that any search reads.

The differences from OpenSearch are in the [compatibility table](../../reference/compatibility/).
