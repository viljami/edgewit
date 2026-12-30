---
title: Transforms
description: Keep one document for each customer, sensor or day, written once or kept up to date as new documents come, with OpenSearch's transform API.
---

A transform groups the documents of an index and writes one document for each group into another index: the sales of each
customer, the last reading of each sensor, the errors of each day. The other index is small, and any search works on it.
The API is that of [OpenSearch's index transforms](https://docs.opensearch.org/3.10/im-plugin/index-transforms/index/),
since 22.5.0.

## Try it first

```bash
curl -X POST 'localhost:9200/sales/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {}}
{"customer": 1, "price": 20, "at": "2026-12-01T08:10:00Z"}
{"index": {}}
{"customer": 1, "price": 5, "at": "2026-12-03T10:00:00Z"}
{"index": {}}
{"customer": 2, "price": 12, "at": "2026-12-02T21:15:00Z"}
'
curl -X POST localhost:9200/_plugins/_transform/_preview -H 'content-type: application/json' -d '{"transform": {
  "description": "What each customer bought",
  "source_index": "sales",
  "target_index": "customers",
  "schedule": {"interval": {"period": 1, "unit": "Minutes"}},
  "page_size": 1000,
  "groups": [{"terms": {"source_field": "customer"}}],
  "aggregations": {
    "spent": {"sum": {"field": "price"}},
    "last_seen": {"max": {"field": "at"}}
  }
}}'
```

`_preview` shows the first ten documents and writes nothing:

```json
{"documents": [
  {"_doc_count": 2, "transform._doc_count": 2, "customer": 1, "spent": 25.0, "last_seen": 1796292000000},
  {"_doc_count": 1, "transform._doc_count": 1, "customer": 2, "spent": 12.0, "last_seen": 1796246100000}
]}
```

Send the same body with `PUT /_plugins/_transform/customers` to create it. It runs a minute later, writes `customers`, and
turns itself off. With `"continuous": true` in the body it stays on.

## Keep it up to date

A continuous transform looks at each time of its schedule for what was written since the last run. It finds the groups
that the new documents are in and computes those again, and leaves the others alone. So a run after a thousand new sales
costs about as much as the customers who bought something, not as much as all sales.

A document counts from the refresh after it was written. A deleted document stays in its group until another document of
that group is written, as in OpenSearch.

## The definition

| Field | What it says |
|---|---|
| `source_index` | The index to read. Wildcards and commas work |
| `target_index` | The index to write. It is created with a mapping for the groups if it is not there |
| `data_selection_query` | Which documents count. All of them without it |
| `groups` | What to group by, see below |
| `aggregations` | What to compute for each group: `sum`, `min`, `max`, `avg`, `value_count`, `percentiles`, or [something of your own](#compute-something-of-your-own) |
| `schedule` | When to run: an `interval`, or a `cron` expression with a `timezone` |
| `continuous` | Whether to go on after the first run. `false` without it |
| `page_size` | How many groups to compute at once: up to 10,000, or 1,000 when it is continuous. Take fewer on a small machine |
| `enabled` | Whether it is on. `true` without it |

A group has a `source_field`, and a `target_field` if the target is to call it something else:

- `{"terms": {"source_field": "customer"}}`: each value of a field.
- `{"histogram": {"source_field": "price", "interval": 10}}`: ranges of a number.
- `{"date_histogram": {"source_field": "at", "calendar_interval": "1d", "timezone": "Europe/Helsinki", "format": "yyyy-MM-dd"}}`:
  ranges of time, with a `fixed_interval` or a `calendar_interval`.

With several groups, each combination that occurs gets a document. Documents without a value are a group of their own,
with `null`.

`transform._doc_count` says how many documents a group has. Sum it to count them over several groups.

An interval counts in `Seconds`, `Minutes`, `Hours` or `Days` from its `start_time`, in milliseconds since 1970, or from
now without one:

```json
{"schedule": {"cron": {"expression": "0 6 * * *", "timezone": "Europe/Helsinki"}}}
```

## Compute something of your own

`sum`, `min`, `max`, `avg`, `value_count` and `percentiles` give numbers. `scripted_metric` gives whatever its [scripts](../scripts/#a-result-of-your-own) make
(37.0.0), such as the last order of each customer as an object:

```json
"aggregations": {
  "last_order": { "scripted_metric": {
    "init_script": "state.at = 0L; state.total = 0.0",
    "map_script": "long at = doc['at'].value.toInstant().toEpochMilli(); if (at > state.at) { state.at = at; state.total = doc['total'].value }",
    "combine_script": "return state",
    "reduce_script": "def last = states[0]; for (s in states) { if (s.at > last.at) { last = s } } return last"
  } }
}
```

The target then has `last_order.at` and `last_order.total`.

## See how far it is

```bash
curl localhost:9200/_plugins/_transform/customers/_explain
```

```json
{"customers": {
  "metadata_id": "AaKxQOPALowSDRuHl06J",
  "transform_metadata": {
    "transform_id": "customers",
    "status": "started",
    "failure_reason": null,
    "last_updated_at": 1798270149688,
    "stats": {
      "pages_processed": 2, "documents_processed": 3, "documents_indexed": 2,
      "index_time_in_millis": 18, "search_time_in_millis": 7
    },
    "continuous_stats": {"last_timestamp": 1798270149568, "documents_behind": {"sales": 0}}
  }
}}
```

`documents_behind` is how many writes the next run has to look at. A run that fails says why in `failure_reason` and turns
the transform off. Correct the cause, then start it again.

| Request | What it does |
|---|---|
| `GET /_plugins/_transform` | Lists transforms: `search`, `from`, `size`, `sortField` and `sortDirection` |
| `POST /_plugins/_transform/{id}/_start` | Turns it on. One that finished goes over the whole source again |
| `POST /_plugins/_transform/{id}/_stop` | Turns it off, and ends a run that goes on. After `_start` it goes on from there |
| `PUT /_plugins/_transform/{id}?if_seq_no=…&if_primary_term=1` | Changes the schedule, the description, `page_size` or `enabled`. What the documents depend on cannot change |
| `DELETE /_plugins/_transform/{id}` | Deletes one that is off, or any with `force=true`. The target stays |

## Permissions

A transform reads and writes as the user who wrote it last, with the roles that the user has when it runs. That user needs
`indices:data/read/search` on the source, and the right to create and write the target. Hidden documents and fields stay
hidden: what the user cannot see is not in the target. Everybody who can read the target sees what is there, so give that
right with care.

Creating, starting and deleting transforms takes the cluster permission `cluster:admin/opendistro/transform/*`.

To let each team see and change only its own transforms, [keep teams apart](../users-and-roles/#keep-teams-apart) (28.5.0).

## Transform or rollup?

Take a **transform** when you want documents about things: customers, devices, days. The target is a plain index. Take a
[**rollup**](../rollups/) when you want to keep old measurements in less space and go on asking the same aggregations of them: a rollup
index answers searches as if it still had every reading.

The differences from OpenSearch are in the
[compatibility table](../../reference/compatibility/).
