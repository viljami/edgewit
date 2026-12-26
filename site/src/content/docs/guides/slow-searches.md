---
title: Slow searches
description: Ask a search what each of its parts took, and find the clause to change.
---

Since 9.0.0, `"profile": true` in a search tells what each clause, aggregation and fetch took on every shard. The answer
has OpenSearch's form, so tools that draw it work with Edgewit too.

If you do not know yet which search is slow, let the [slow log](../configuration/#find-slow-searches-and-writes) find it.

```bash
curl 'localhost:9200/shop/_search?filter_path=profile' -H 'content-type: application/json' -d '{
  "profile": true,
  "query": {"bool": {
    "must": {"match": {"title": "red mug"}},
    "filter": [{"wildcard": {"shop": "*-1*"}}, {"range": {"price": {"lt": 20}}}]
  }},
  "aggs": {"shops": {"terms": {"field": "shop"}}}
}'
```

## The query

`profile.shards[].searches[].query` is a tree of the clauses. Without the `breakdown`, this one reads:

| Clause | `time_in_nanos` |
|---|---|
| `BooleanQuery` `+(title:red title:mug) #shop:*-1* #IndexOrDocValuesQuery(…)` | 54,906,922 |
| &nbsp;&nbsp;`WildcardQuery` `shop:*-1*` | 16,613,325 |
| &nbsp;&nbsp;`IndexOrDocValuesQuery` `price:[* TO 20}` | 7,273,678 |
| &nbsp;&nbsp;`BooleanQuery` `title:red title:mug` | 23,508,106 |

A clause's time includes that of the clauses under it: the wildcard is 16.6 of the 54.9 ms. `breakdown` splits it:

| Work | What Edgewit does |
|---|---|
| `create_weight` | reads the query, finds the terms of a pattern, reads the objects of a `nested` query |
| `build_scorer` | opens the lists of documents in a segment |
| `next_doc` | goes to the next match; most of it in the clause that leads |
| `advance` | goes to a document that another clause found |
| `score` | scores a match |

Each has a `_count`: how many times it was done. A filter with an `advance_count` near the size of the index is asked
about almost every document.

## The rest

- `searches[].collector`: the whole query phase of the shard, with the aggregations as a child. This is the search as it
  runs without `profile`.
- `searches[].rewrite_time`: building the query.
- `aggregations`: each one with `collect_count`, the documents it read. Its time includes the aggregations inside it.
- `fetch`: reading and showing the hits of the page, highlights included.

## Buckets in buckets

The innermost `terms` costs least when it has nothing inside: Edgewit then counts its values by number and makes only
the buckets that it shows. A million documents, with 1,000 keywords in each of 1,000 numbers:

| The inner `terms` | Time |
|---|---|
| nothing inside | 65 ms |
| a `terms` inside | 1.3 s |

This holds for keywords, whole numbers, dates and booleans, without `missing`, `include` or `exclude`. If you need the
third level for a few buckets only, ask for the first two, and then for the third with a `filter` on what you chose.

## Which page searches the most

Name what a search is for in `stats`, or in the URL as `?stats=search-box`:

```sh
curl 'localhost:9200/shop/_search' -H 'Content-Type: application/json' -d '{
  "query": { "match": { "name": "lamp" } },
  "stats": ["search-box"]
}'

curl 'localhost:9200/shop/_stats/search?groups=*&filter_path=_all.total.search.groups.*.query*'
```

```json
{ "_all": { "total": { "search": { "groups": {
  "search-box": { "query_total": 1, "query_time_in_millis": 0, "query_current": 0 }
} } } } }
```

`groups` takes names, `*` patterns or `_all`; `_nodes/stats/indices/search` takes it too. The counts start at 0 when the server starts, one per
shard searched. Keep the names few: a shard counts 1,000 of them.

## What to know

- Hits, scores and aggregations are the same with and without `profile`. Edgewit runs the search as always, then twice
  more to time it, so a profiled search costs about three.
- Clauses that Edgewit runs together, such as nested `bool`s, are timed apart. Their sum can be more than `collector`.
- The timed runs find the data in memory. When `took` is far above `collector`, the time went to reading the disk or
  waiting for other searches.
- A user whose roles hide documents (`dls`) gets a 403, as in OpenSearch.
