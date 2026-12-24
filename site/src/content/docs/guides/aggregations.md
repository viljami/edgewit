---
title: Aggregations
description: Put documents on a map, in rings around a place, in blocks of addresses, over time and by size, and find the values that few of them have or that set them apart.
---

Twelve bucket aggregations, all since 13.0.0. Most examples ask an index of six page views:

```bash
curl -X PUT localhost:9200/visits -H 'content-type: application/json' -d '{"mappings": {"properties": {
  "at": {"type": "geo_point"}, "ip": {"type": "ip"}, "page": {"type": "keyword"},
  "ms": {"type": "integer"}, "status": {"type": "integer"}, "when": {"type": "date"}
}}}'
curl -X POST 'localhost:9200/visits/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {}}
{"at": [24.94, 60.17], "ip": "10.0.0.7", "page": "/", "ms": 120, "status": 200, "when": "2026-12-01T08:10:00Z"}
{"index": {}}
{"at": [24.95, 60.18], "ip": "10.0.0.8", "page": "/cart", "ms": 900, "status": 200, "when": "2026-12-01T08:50:00Z"}
{"index": {}}
{"at": [24.66, 60.21], "ip": "10.0.1.20", "page": "/", "ms": 80, "status": 200, "when": "2026-12-01T14:05:00Z"}
{"index": {}}
{"at": [22.27, 60.45], "ip": "192.168.1.5", "page": "/cart", "ms": 1500, "status": 500, "when": "2026-12-02T09:30:00Z"}
{"index": {}}
{"at": [23.76, 61.50], "ip": "192.168.1.9", "page": "/", "ms": 200, "status": 200, "when": "2026-12-02T21:15:00Z"}
{"index": {}}
{"at": [24.93, 60.16], "ip": "10.0.0.9", "page": "/adminn", "ms": 30, "status": 404, "when": "2026-12-03T10:00:00Z"}
'
```

Each body below goes to `localhost:9200/visits/_search?size=0`.

## Over time

`auto_date_histogram` takes the number of buckets that fit on the chart and finds the interval.

```json
{"aggs": {"days": {
  "auto_date_histogram": {"field": "when", "buckets": 4},
  "aggs": {"ms": {"max": {"field": "ms"}}}
}}}
```

| `key_as_string` | `doc_count` | `ms` |
|---|---|---|
| `2026-12-01T00:00:00.000Z` | 3 | 900.0 |
| `2026-12-02T00:00:00.000Z` | 2 | 1500.0 |
| `2026-12-03T00:00:00.000Z` | 1 | 30.0 |

`interval` in the answer is `1d`. With `"buckets": 8` it would be `12h`. `minimum_interval`, from `second` to `year`,
keeps the buckets from getting shorter.

## By size, without bounds

`variable_width_histogram` puts numbers that are close together into one bucket.

```json
{"aggs": {"load": {"variable_width_histogram": {"field": "ms", "buckets": 3}}}}
```

| `min` | `key` | `max` | `doc_count` |
|---|---|---|---|
| 30.0 | 107.5 | 200.0 | 4 |
| 900.0 | 900.0 | 900.0 | 1 |
| 1500.0 | 1500.0 | 1500.0 | 1 |

`key` is the average of the bucket. Four views are fast, and two are slow in their own way.

## A map

`geotile_grid` counts the documents in each tile of a web map. The key is `zoom/x/y`, as in the URL of the tile.

```json
{"aggs": {"cells": {
  "geotile_grid": {"field": "at", "precision": 7},
  "aggs": {"ms": {"avg": {"field": "ms"}}}
}}}
```

| `key` | `doc_count` | `ms` |
|---|---|---|
| `7/72/37` | 4 | 282.5 |
| `7/72/36` | 1 | 200.0 |
| `7/71/36` | 1 | 1500.0 |

`precision` goes from 0, the whole world, to 29. `bounds` keeps the part of the map on screen: `{"top_left": "61,24",
"bottom_right": "60,25"}`. `geohash_grid` names its cells by geohash, with a `precision` of 1 to 12 letters or a size
such as `"10km"`.

## Rings around a place

```json
{"aggs": {"away": {"geo_distance": {
  "field": "at", "origin": "60.17,24.94", "unit": "km",
  "ranges": [{"to": 50}, {"from": 50, "to": 200}]
}}}}
```

Four views come from within 50 km of Helsinki, two from between 50 and 200 km.

## Blocks of addresses

```json
{"aggs": {"nets": {"ip_range": {"field": "ip", "ranges": [
  {"mask": "10.0.0.0/24", "key": "office"},
  {"mask": "192.168.0.0/16", "key": "vpn"}
]}}}}
```

`office` has 3 and `vpn` 2. A range takes `from` and `to` in place of a `mask`, and IPv6 addresses.

## Rare values

`terms` shows the most common values, `rare_terms` those that few documents have: a mistyped page, a process seen on
one host. `top_hits` inside shows the document.

```json
{"aggs": {"odd": {
  "rare_terms": {"field": "page"},
  "aggs": {"seen": {"top_hits": {"size": 1, "_source": ["ip"]}}}
}}}
```

The only bucket is `/adminn`, asked for by `10.0.0.9`. `max_doc_count` (1 to 100) says how many documents still count as
few. OpenSearch may miss a rare value; Edgewit counts them all.

## What filters share

```json
{"aggs": {"both": {"adjacency_matrix": {"filters": {
  "slow": {"range": {"ms": {"gte": 800}}},
  "failed": {"range": {"status": {"gte": 400}}}
}}}}}
```

| `key` | `doc_count` |
|---|---|
| `failed` | 2 |
| `failed&slow` | 1 |
| `slow` | 2 |

One view of the two slow ones failed. An index allows 100 filters (`index.max_adjacency_matrix_filters`).

## What sets a result apart

Ten messages to a help desk:

```bash
curl -X PUT localhost:9200/tickets -H 'content-type: application/json' -d '{"mappings": {"properties": {
  "text": {"type": "text", "analyzer": "english"}, "by": {"type": "keyword"}
}}}'
curl -X POST 'localhost:9200/tickets/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {}}
{"by": "ann", "text": "The printer is offline after the update"}
{"index": {}}
{"by": "ann", "text": "Printer prints blank pages since the update"}
{"index": {}}
{"by": "bo", "text": "My password does not work"}
{"index": {}}
{"by": "ann", "text": "The printer in room 4 is offline again"}
{"index": {}}
{"by": "cy", "text": "I cannot open the invoice"}
{"index": {}}
{"by": "cy", "text": "The invoice has the wrong address"}
{"index": {}}
{"by": "bo", "text": "The password reset mail does not arrive"}
{"index": {}}
{"by": "dee", "text": "Printer offline, the queue is full"}
{"index": {}}
{"by": "cy", "text": "How do I change my address"}
{"index": {}}
{"by": "dee", "text": "The screen stays black after the update"}
'
```

What else do the messages about printers say? `significant_text` compares their words with those of the whole index. It
reads each message again, so put it in a `sampler`, which passes on the 100 best matches of each shard.

```json
{
  "query": {"match": {"text": "printer"}},
  "aggs": {"best": {
    "sampler": {"shard_size": 100},
    "aggs": {"words": {"significant_text": {"field": "text", "min_doc_count": 2}}}
  }}
}
```

| `key` | `doc_count` | `bg_count` | `score` |
|---|---|---|---|
| `printer` | 4 | 4 | 1.5 |
| `offlin` | 3 | 3 | 1.125 |
| `updat` | 2 | 3 | 0.333 |

Every message with "offline" is about a printer; of the three with "update", two are. The keys are the stems that the
`english` analyzer makes. `min_doc_count` is 3 unless you say otherwise. `"filter_duplicate_text": true` skips passages
that an earlier message had, such as a quoted reply.

`significant_terms` does the same for keywords, numbers, dates and addresses:

```json
{
  "query": {"match": {"text": "printer"}},
  "aggs": {"who": {"significant_terms": {"field": "by", "min_doc_count": 2}}}
}
```

The one bucket is `ann`, who wrote three of ten messages and three of the four about printers. `background_filter`
compares with part of the index, such as last week's documents.

`diversified_sampler` takes one document of each value of a `field`, or `max_docs_per_value` of them, so that one busy
writer does not fill the sample.
