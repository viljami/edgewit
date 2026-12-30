---
title: Words near each other
description: Find texts by the order of their words and the gaps between them, with intervals and the span queries.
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
`contained_by`, `overlapping`, their opposites with `not_`, `before` and `after`, and a [`script`](../scripts/#choose-words-and-places) (36.3.0) that sees where a place starts and ends.

## What the score of `intervals` says

The closer the words, the higher the score, from 0 to the `boost`. How long the text is, and how rare its words are, does not count. To rank by both, put
`intervals` into the `should` of a `bool` with a `match` in its `must`.

## Span queries

The `span_*` queries (16.1.0) ask the same questions in smaller pieces, and score like `match`: rare words count more, and so does a short text. This one finds "cold" and
"porridge" with one word between them at most, in any order, among the first five words:

```json
POST /recipes/_search
{"query": {"span_first": {
  "match": {"span_near": {
    "clauses": [{"span_term": {"text": "cold"}}, {"span_term": {"text": "porridge"}}],
    "slop": 1, "in_order": false
  }},
  "end": 5
}}}
```

The hits are `1` and `2`.

| Query | Finds |
|---|---|
| `span_term` | a word, as the index has it: `span_term` does not split or lower-case its text |
| `span_multi` | a word that a `prefix`, `wildcard`, `regexp`, `fuzzy` or `range` stands for |
| `span_near` | its `clauses` with at most `slop` words between them; `in_order` is `true` unless you say otherwise. A `span_gap` among them stands for a number of words |
| `span_or` | any of its `clauses` |
| `span_not` | `include` where `exclude` is not over it, nor within `pre` words before and `post` words after |
| `span_first` | `match` that is over after `end` words |
| `span_containing` | `big` with `little` in it |
| `span_within` | `little` inside `big` |
| `field_masking_span` | `query` on one field as if it were on `field`, to mix a stemmed field and an exact one in one `span_near` |

Only the outermost query takes a `boost`.

## Limits

Queries may hold 1024 words. In `intervals` a pattern may stand for 128 words of a segment before it is refused, and in
`span_multi` for 1024 of a shard. What differs from OpenSearch is on the
[compatibility page](../../reference/compatibility/).
