---
title: Words near each other
description: Find texts by the order of their words and the gaps between them with the intervals query.
---

"Dog bites man" and "man bites dog" have the same words. `match` finds both, and `match_phrase` only what is written word for word.
The query `intervals` (15.4.0) finds texts by where their words are.

```bash
curl -X PUT 'localhost:9200/recipes' -H 'content-type: application/json' -d '{
  "mappings": {"properties": {"text": {"type": "text"}}}
}'
curl -X POST 'localhost:9200/recipes/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {"_id": "1"}}
{"text": "Serve the porridge cold, with berries"}
{"index": {"_id": "2"}}
{"text": "A cold oat porridge for warm mornings"}
{"index": {"_id": "3"}}
{"text": "Cold hands? Warm them with a bowl of hot porridge"}
'
```

## In order, or not

```json
POST /recipes/_search
{"query": {"intervals": {"text": {
  "match": {"query": "cold porridge", "max_gaps": 1}
}}}}
```

The hits are `1` and `2`: "porridge cold" and "cold oat porridge". In `3` eight words lie between.

| Parameter | Means |
|---|---|
| `max_gaps` | how many other words may be among them; `-1`, the default, is any number |
| `mode` | `ordered`, `unordered` (the default), or `unordered_no_overlap`, where one word cannot stand for two |
| `analyzer` | splits the text in another way than the field does |
| `use_field` | looks in another field of the document, such as one with stemmed words |

## Rules made of rules

`all_of` needs every rule in it, `any_of` one of them. `max_gaps` and `mode` of `all_of` say how the parts lie to each other:

```json
POST /recipes/_search
{"query": {"intervals": {"text": {
  "all_of": {
    "mode": "ordered", "max_gaps": 3,
    "intervals": [
      {"any_of": {"intervals": [{"match": {"query": "cold"}}, {"match": {"query": "hot"}}]}},
      {"prefix": {"prefix": "porr"}}
    ]
  }
}}}}
```

The hits are `2` and `3`. Besides `prefix`, one word may be a `wildcard`, a `regexp` or a `fuzzy`.

## Near this, but not that

A `filter` keeps the places that lie as it says to those of another rule. This one finds porridge, unless it is hot:

```json
POST /recipes/_search
{"query": {"intervals": {"text": {
  "match": {
    "query": "porridge",
    "filter": {"not_contained_by": {"match": {"query": "hot porridge", "max_gaps": 0, "mode": "ordered"}}}
  }
}}}}
```

The hits are `1` and `2`. A text with hot porridge and cold porridge would be found too, for the cold one. The filters are `containing`,
`contained_by`, `overlapping`, their opposites with `not_`, `before` and `after`.

## What the score says

The closer the words, the higher the score, from 0 to the `boost`. How long the text is, and how rare its words are, does not count. To rank by both, put
`intervals` into the `should` of a `bool` with a `match` in its `must`.

Queries may hold 1024 words, and a pattern may stand for 128 words of a segment before it is refused. What differs from OpenSearch is on the
[compatibility page](../../reference/compatibility/).
