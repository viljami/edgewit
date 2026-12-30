---
title: Aggregations
description: Put documents on a map, in rings around a place, in blocks of addresses, over time and by size, and find the values that few of them have or that set them apart.
---

Bucket aggregations beyond `terms` and `range`. Most examples ask an index of six page views:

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

`children` and `parent` have a guide of their own: [Parents and children](../parents-and-children/#count-over-both).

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

## The week to come

`moving_avg` smooths a row of buckets, and with `predict` it adds the buckets that come next (since 37.1.0). A library counts the books it lends:

```bash
lent=(12 14 13 15 21 34 28  13 15 15 17 23 37 30  15 16 17 18 25 40 33  16 18 18 20 27 43 36)
for day in ${!lent[@]}; do
  printf '{"index": {}}\n{"day": "%s", "books": %s}\n' "$(date -ud "2026-11-02 + $day days" +%F)" "${lent[$day]}"
done | curl -X POST 'localhost:9200/loans/_bulk?refresh=true' -H 'content-type: application/x-ndjson' --data-binary @-
```

Saturdays are the busiest, and each week lends a little more than the last. `holt_winters` follows both. This body goes to `localhost:9200/loans/_search?size=0`:

```json
{"aggs": {"days": {
  "date_histogram": {"field": "day", "calendar_interval": "day", "format": "yyyy-MM-dd"},
  "aggs": {
    "books": {"sum": {"field": "books"}},
    "next": {"moving_avg": {
      "buckets_path": "books", "window": 28, "predict": 7, "format": "0",
      "model": "holt_winters", "settings": {"type": "mult", "period": 7}
    }}
  }
}}}
```

| | Mon | Tue | Wed | Thu | Fri | Sat | Sun |
|---|---|---|---|---|---|---|---|
| last week, `books` | 16 | 18 | 18 | 20 | 27 | 43 | 36 |
| 30 November to 6 December, `next` | 17 | 19 | 19 | 21 | 29 | 46 | 38 |

| `model` | follows | `settings` |
|---|---|---|
| `simple` | the average of the `window` | |
| `linear` | the same, the newest weighing most | |
| `ewma` | the same, older ones fading faster | `alpha` |
| `holt` | a trend | `alpha`, `beta` |
| `holt_winters` | a trend and a season | `alpha`, `beta`, `gamma`, `period`, `type` (`add` or `mult`), `pad` |

With `"minimize": true`, Edgewit looks for the `alpha`, `beta` and `gamma` that would have foretold the last `window` best. It needs twice the `window` in
buckets; with fewer, it keeps yours. `holt_winters` does so unless you say `false`.

## How busy each hour is

A `histogram` or `date_histogram` of a field of [ranges](../mappings/#opening-hours-bookings-and-other-ranges) counts a document in
every bucket that it touches (since 14.0.0). Three bookings, the last without an end:

```bash
curl -X PUT localhost:9200/bookings -H 'content-type: application/json' -d '{"mappings": {"properties": {
  "room": {"type": "keyword"}, "time": {"type": "date_range"}
}}}'
curl -X POST 'localhost:9200/bookings/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {}}
{"room": "Aalto", "time": {"gte": "2026-05-04T09:00", "lt": "2026-05-04T11:00"}}
{"index": {}}
{"room": "Saarinen", "time": {"gte": "2026-05-04T10:30", "lt": "2026-05-04T12:00"}}
{"index": {}}
{"room": "Engel", "time": {"gte": "2026-05-04T10:00"}}
'
curl -X POST 'localhost:9200/bookings/_search?size=0' -H 'content-type: application/json' -d '{"aggs": {"hours": {
  "date_histogram": {
    "field": "time", "fixed_interval": "1h",
    "hard_bounds": {"min": "2026-05-04T09:00", "max": "2026-05-04T13:00"}
  }
}}}'
```

| `key_as_string` | `doc_count` |
|---|---|
| `2026-05-04T09:00:00.000Z` | 1 |
| `2026-05-04T10:00:00.000Z` | 3 |
| `2026-05-04T11:00:00.000Z` | 2 |
| `2026-05-04T12:00:00.000Z` | 1 |
| `2026-05-04T13:00:00.000Z` | 1 |

| Parameter | What it does |
|---|---|
| `hard_bounds` | makes no bucket outside `min` and `max`. Without it, the booking without an end is a 429: its buckets need more memory than the node may use |
| `extended_bounds` | shows empty buckets up to `min` and `max` |
| `order` | sorts the buckets: `{"_count": "desc"}` puts the busiest hour first, and `{"price.max": "asc"}` sorts by a metric inside |
| `offset` | moves where buckets start: a `calendar_interval` of `day` with `"offset": "+6h"` runs from 06:00 to 06:00 |

All four work on fields of single values too.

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

## Percentiles

`percentiles` says how slow the slowest requests are, `percentile_ranks` how many were faster than a limit. Both
estimate, in one of two ways:

```json
{"size": 0, "aggs": {
  "p": {"percentiles": {"field": "ms", "percents": [50, 99], "hdr": {"number_of_significant_value_digits": 3}}},
  "under_a_second": {"percentile_ranks": {"field": "ms", "values": [1000], "hdr": {}}}
}}
```

| | How exact | For |
|---|---|---|
| `tdigest`, the default | best near 0 and 100; a higher `compression` than 100 is closer | any numbers |
| `hdr` (23.6.0) | `3` digits: within 0.1 % of a value that occurs, at every percent | numbers from 0 up, such as latencies |

## Do two numbers go together?

`matrix_stats` compares fields two by two. Does an answer take longer when it is larger?

```json
{"size": 0, "aggs": {"m": {"matrix_stats": {"fields": ["ms", "bytes"]}}}}
```

```json
{"doc_count": 5, "fields": [
  {"name": "ms", "count": 5, "mean": 120.0, "variance": 5800.0, "skewness": 0.17, "kurtosis": 1.65,
   "covariance": {"ms": 5800.0, "bytes": 72250.0}, "correlation": {"ms": 1.0, "bytes": 0.99}},
  …
```

A `correlation` near 1 says that both grow together, near -1 that one falls as the other grows, and near 0 that neither
says much about the other. Only documents with every field count, unless `missing` gives a value: `"missing": {"bytes": 0}`.
Of several values in a document, `mode` takes the `avg`, `min`, `max`, `sum` or `median`. (24.1.0)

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

A square tile near Helsinki covers a quarter of the ground that one on the equator does. The hexagons of `geohex_grid`
(22.8.0) shrink to half at most, wherever they are, and each has its six neighbours at about the same distance. `precision` goes from 0,
with 4,357,000 km² each on average, over 5, the default, with 253 km², to 15, with 0.9 m². The key is the cell's address in
[H3](https://h3geo.org), which map libraries draw:

```json
{"aggs": {"cells": {"geohex_grid": {"field": "at", "precision": 5}}}}
```

| `key` | `doc_count` |
|---|---|
| `851126d3fffffff` | 3 |
| `85112497fffffff` | 1 |
| `85089d07fffffff` | 1 |
| `8508996bfffffff` | 1 |

`size`, `bounds` and aggregations inside work as with the tiles.

### Areas and routes

On a `geo_shape` field (23.6.0), `geotile_grid` and `geohash_grid` count a shape in every cell it reaches, and
`geo_bounds` finds the box around all of them. Two delivery areas and a ferry route:

```json
{"size": 0, "aggs": {
  "tiles": {
    "geotile_grid": {"field": "area", "precision": 10},
    "aggs": {"names": {"terms": {"field": "name"}}}
  },
  "around": {"geo_bounds": {"field": "area"}}
}}
```

| `key` | `doc_count` | `names` |
|---|---|---|
| `10/583/296` | 3 | centre, ferry, harbour |
| `10/582/296` | 2 | centre, harbour |

`around` goes from 60.19 N, 24.90 E to 60.10 N, 25.02 E. A fine grid over a large area has many cells:
100 km by 100 km in the middle of Finland reach about 50 tiles at `precision` 10, and four times as many at each step up.

### Every tile, in pages

A map of a whole country has more tiles than one answer should hold. As a source of a `composite`, `geotile_grid` gives
them in pages, here with the pages that people saw in each:

```json
{"size": 0, "aggs": {"map": {"composite": {"size": 3, "sources": [
  {"tile": {"geotile_grid": {"field": "at", "precision": 7}}},
  {"page": {"terms": {"field": "page"}}}
]}}}}
```

| `key` | `doc_count` |
|---|---|
| `{"tile": "7/71/36", "page": "/cart"}` | 1 |
| `{"tile": "7/72/36", "page": "/"}` | 1 |
| `{"tile": "7/72/37", "page": "/"}` | 2 |

The answer ends with `"after_key": {"tile": "7/72/37", "page": "/"}`. Send it back as `after` for the next
page, until no buckets come. `missing_bucket` counts the documents without a place under `null`.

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

## Numbers as text, and fields that are not there

`value_type` says what the values are. With `string`, `terms` counts numbers by their text, so `include` can be a
pattern (since 21.0.0):

```json
{"aggs": {"errors": {"terms": {"field": "status", "value_type": "string", "include": "[45].*"}}}}
```

`"404"` and `"500"` have one view each. On a field that an index does not have, `value_type` says how to read `missing`:

```json
{"aggs": {"load": {"avg": {"field": "bytes", "value_type": "long", "missing": 0}}}}
```

The average is `0.0`. Other types are `double`, `date`, `boolean` and `ip`. One that does not fit the field is a 400, such
as `long` on a `keyword`.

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

## The same question again

A dashboard sends the same aggregations each time somebody opens it. Each shard keeps what it found for them, and gives it again while it has the same
documents to show (32.0.0). After one of the bodies above was sent twice, `_stats` says:

```bash
curl 'localhost:9200/visits/_stats/request_cache?filter_path=_all.primaries'
```

```json
{"_all": {"primaries": {"request_cache": {"evictions": 0, "hit_count": 1, "memory_size_in_bytes": 1748, "miss_count": 1}}}}
```

| A request | is kept |
|---|---|
| `_count`, or a search with `"size": 0` | yes |
| a search with hits | with `?request_cache=true` |
| `?request_cache=false` | no |
| one with `now` or an unseeded `random_score` | no; `now/d` counts as `now` |
| one from a user whose roles hide documents or fields | no |

A refresh that shows a new document ends an answer, so an index that takes writes every second gains little, and last week's index much. For a time
range that ends now, send the hour or the minute as a date instead of `now`: everybody who opens the dashboard in that minute asks the same.

`"index.requests.cache.enable": false` turns it off for an index, and `indices.requests.cache.enabled` for the cluster. The answers of a node have 1% of its
memory ([`indices.requests.cache.size`](../configuration/)); the one that nobody asked for the longest goes first.
`POST /visits/_cache/clear` empties it.
