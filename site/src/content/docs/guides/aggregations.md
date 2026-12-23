---
title: Aggregations
description: Put documents on a map, in rings around a place, in blocks of addresses, and find the values that few of them have.
---

Six bucket aggregations, all since vNEXT. The examples ask an index of six page views:

```bash
curl -X PUT localhost:9200/visits -H 'content-type: application/json' -d '{"mappings": {"properties": {
  "at": {"type": "geo_point"}, "ip": {"type": "ip"}, "page": {"type": "keyword"},
  "ms": {"type": "integer"}, "status": {"type": "integer"}
}}}'
curl -X POST 'localhost:9200/visits/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {}}
{"at": [24.94, 60.17], "ip": "10.0.0.7", "page": "/", "ms": 120, "status": 200}
{"index": {}}
{"at": [24.95, 60.18], "ip": "10.0.0.8", "page": "/cart", "ms": 900, "status": 200}
{"index": {}}
{"at": [24.66, 60.21], "ip": "10.0.1.20", "page": "/", "ms": 80, "status": 200}
{"index": {}}
{"at": [22.27, 60.45], "ip": "192.168.1.5", "page": "/cart", "ms": 1500, "status": 500}
{"index": {}}
{"at": [23.76, 61.50], "ip": "192.168.1.9", "page": "/", "ms": 200, "status": 200}
{"index": {}}
{"at": [24.93, 60.16], "ip": "10.0.0.9", "page": "/adminn", "ms": 30, "status": 404}
'
```

Each body below goes to `localhost:9200/visits/_search?size=0`.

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
