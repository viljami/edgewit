---
title: Sorting
description: Order hits by a field, by the distance from a place, or by the cheapest offer in stock, and decide where documents without a value go.
---

A chain of cafés keeps a document for each branch, with its place and its menu:

```sh
curl -X PUT localhost:9200/cafes -H 'Content-Type: application/json' -d '{
  "mappings": { "properties": {
    "name": { "type": "keyword" },
    "rating": { "type": "float" },
    "at": { "type": "geo_point" },
    "menu": { "type": "nested", "properties": {
      "item": { "type": "keyword" },
      "price": { "type": "double" }
    } }
  } }
}'

curl -X POST 'localhost:9200/cafes/_bulk?refresh=true' -H 'Content-Type: application/x-ndjson' -d '
{ "index": { "_id": "1" } }
{ "name": "Harbour", "rating": 4.6, "at": "60.167,24.953", "menu": [{ "item": "espresso", "price": 3.2 }, { "item": "bun", "price": 2.0 }] }
{ "index": { "_id": "2" } }
{ "name": "Station", "rating": 4.1, "at": "60.171,24.941", "menu": [{ "item": "espresso", "price": 2.8 }, { "item": "bun", "price": 4.5 }] }
{ "index": { "_id": "3" } }
{ "name": "Park", "at": "60.182,24.925", "menu": [{ "item": "bun", "price": 1.5 }] }
'
```

## By a field

```sh
curl localhost:9200/cafes/_search -H 'Content-Type: application/json' -d '{
  "sort": [{ "rating": { "order": "desc", "missing": "_last" } }, "name"]
}'
```

Park has no rating and comes last, which is also what happens without `missing`. `_first` puts it first, and a number sorts it as if that were
its rating. `name` decides between equal ratings.

A document with several values sorts by the smallest in `asc` and by the largest in `desc`. `mode` changes that: `min`, `max`, `sum`,
`avg` or `median`.

## By distance

The nearest café to the cathedral, with the kilometres in `sort`:

```sh
curl 'localhost:9200/cafes/_search?filter_path=hits.hits._source.name,hits.hits.sort' -H 'Content-Type: application/json' -d '{
  "sort": [{ "_geo_distance": { "at": { "lat": 60.1704, "lon": 24.9522 }, "unit": "km" } }]
}'
```

Give a list of points to measure from the nearest of them. `_geo_distance` came in 14.7.0.

## By the objects of a list

The cheapest espresso, not the cheapest thing on the menu:

```sh
curl 'localhost:9200/cafes/_search?filter_path=hits.hits._source.name,hits.hits.sort' -H 'Content-Type: application/json' -d '{
  "sort": [{ "menu.price": { "nested": {
    "path": "menu",
    "filter": { "term": { "menu.item": "espresso" } }
  } } }]
}'
```

```json
{ "hits": { "hits": [
  { "_source": { "name": "Station" }, "sort": [2.8] },
  { "_source": { "name": "Harbour" }, "sort": [3.2] },
  { "_source": { "name": "Park" }, "sort": ["Infinity"] }
] } }
```

`filter` picks the objects whose prices count. Without it, Park would come first with its bun for 1.5. A café without espresso is missing the value,
so `missing` says where it goes. `nested` came in 14.7.0, and the field must be mapped as [`nested`](../mappings/#lists-of-objects).

For lists inside lists, put a second `nested` in the first, with its own `path` and `filter`.

## The next page

`search_after` takes the `sort` values of the last hit. Add a field that no two documents share, such as `_id`, so that equal values
neither repeat nor drop a hit:

```sh
curl localhost:9200/cafes/_search -H 'Content-Type: application/json' -d '{
  "size": 2,
  "sort": [{ "rating": "desc" }, "_id"],
  "search_after": [4.1, "2"]
}'
```

## An index in order

A shop looks up the latest orders of one customer after another. Tell the index to keep its documents that way:

```sh
curl -X PUT localhost:9200/orders -H 'Content-Type: application/json' -d '{
  "settings": { "index": {
    "sort.field": ["customer", "at"],
    "sort.order": ["asc", "desc"]
  } },
  "mappings": { "properties": {
    "customer": { "type": "keyword" },
    "at": { "type": "date" }
  } }
}'
```

A search with the same `sort` stops after its first hits:

```sh
curl localhost:9200/orders/_search -H 'Content-Type: application/json' -d '{
  "size": 10,
  "sort": [{ "customer": "asc" }, { "at": "desc" }]
}'
```

Of 200,000 orders of 4,000 customers, the first 10 take 1.3 ms instead of 5.4 ms. The index takes 16% more disk, and 15% more
time to fill.

- The `sort` of the search may also be the first fields of the index's: `customer` alone stops early too, `at` alone does not.
- `mode` and `missing` belong to the order. `index.sort.mode` takes `min` or `max`, and `index.sort.missing` takes `_first` or `_last`.
- The fields can be numbers, dates, `boolean`, `ip`, `keyword` and `token_count`, but not fields of `nested` objects.
- The order is chosen when the index is created. For another one, create a new index and copy the documents with `_reindex`.
- `track_total_hits: true` counts every match, so the search reads them all.

A sort by one number or date is fast without this: the search skips blocks of documents that cannot be among the first.
`index.sort` came in 19.12.0.

## Sort by a script

When no field has the value you need, a script makes it:

```json
{ "_script": { "type": "number", "order": "desc", "script": "doc['price'].value * doc['amount'].value" } }
```

`type` is `number` or `string`, and `mode` and `nested` work as for fields (36.1.0). It takes longer than a field, since every match is computed. See
[Search with a script](../scripts/#search-with-a-script).

## What differs from OpenSearch

[Differences](../../reference/compatibility/) lists what differs.
