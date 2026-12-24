---
title: Search as you type
description: Find documents while somebody types with search_as_you_type fields, or offer whole texts with the completion suggester.
---

Two field types answer a search box while somebody types:

| Field type | Finds | For |
|---|---|---|
| `search_as_you_type` (14.6.0) | documents, by any of their words; those with the words side by side come first | results that change with each letter |
| `completion` (8.3.0) | texts that start with what was typed, the highest weight first | a list of texts to pick from |

## Find documents while somebody types

```bash
curl -X PUT 'localhost:9200/shop' -H 'content-type: application/json' -d '{
  "mappings": {"properties": {"name": {"type": "search_as_you_type"}}}
}'
curl -X POST 'localhost:9200/shop/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {"_id": "1"}}
{"name": "Quick brown bread"}
{"index": {"_id": "2"}}
{"name": "Brown bread, quick to bake"}
{"index": {"_id": "3"}}
{"name": "Quilted jacket, brown"}
'
```

Somebody has typed `brown br`:

```bash
curl -X POST 'localhost:9200/shop/_search' -H 'content-type: application/json' -d '{
  "query": {"multi_match": {
    "query": "brown br",
    "type": "bool_prefix",
    "fields": ["name", "name._2gram", "name._3gram"]
  }}
}'
```

The two breads come first, with a score of about 2.1. The jacket has no word pair that starts with "brown br" and gets 1.1.

`name._2gram` and `name._3gram` are part of the type, though `GET /shop/_mapping` does not show them: every two and three words
that stand side by side. `name._index_prefix` holds the first 20 characters of the longest of these.

- **In the order typed only:** `{"match_phrase_prefix": {"name": "quick br"}}` finds document 1 alone.
- **Longer runs:** `"max_shingle_size": 4` adds `name._4gram`; `2` leaves out `name._3gram`.
- **Space on disk:** 100,000 titles of eight words took 118 MB, and 6 MB as `text`. Keep the type for names and titles.

On those titles, `bool_prefix` over the three fields took 0.9 ms after one letter and 4.9 ms after two words and two letters.

## Offer texts

A `completion` field keeps whole texts that a search box can offer.

```bash
curl -X PUT 'localhost:9200/articles' -H 'content-type: application/json' -d '{
  "mappings": {"properties": {
    "title": {"type": "text"},
    "seek": {"type": "completion"}
  }}
}'
curl -X POST 'localhost:9200/articles/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {"_id": "1"}}
{"title": "The Nobel Prize", "seek": {"input": ["Nobel Prize", "Prize of Nobel"], "weight": 10}}
{"index": {"_id": "2"}}
{"title": "Noble gases", "seek": {"input": "Noble gases", "weight": 3}}
'
```

`input` is every text under which the document should come up. `weight`, a whole number from 0 up, puts it before others;
a plain string has weight 1.

## Complete what was typed

```bash
curl -X POST 'localhost:9200/articles/_search' -H 'content-type: application/json' -d '{
  "_source": ["title"],
  "suggest": {"box": {"prefix": "nob", "completion": {"field": "seek", "size": 5}}}
}'
```

```json
"suggest": {"box": [{"text": "nob", "offset": 0, "length": 3, "options": [
  {"text": "Nobel Prize", "_index": "articles", "_id": "1", "_score": 10.0, "_source": {"title": "The Nobel Prize"}},
  {"text": "Noble gases", "_index": "articles", "_id": "2", "_score": 3.0, "_source": {"title": "Noble gases"}}
]}]}
```

- **Misspelled:** `"completion": {"field": "seek", "fuzzy": {}}` finds "Nobel Prize" for `nibel`. The first letter must
  be right (`prefix_length: 1`), and `fuzziness` says how many letters may differ.
- **Each text once:** `"skip_duplicates": true` shows a text once when several documents have it.
- **By pattern:** `"regex": "n[oi]b"` in place of `prefix`.

## Choose how texts are read

The analyzer of the field is `simple`: letters in lower case, split at everything else, so digits do not count. For
product names with numbers, take `"analyzer": "standard"`.

| Parameter | Default | What it does |
|---|---|---|
| `preserve_separators` | `true` | `false` finds "Foo Fighters" for `foof` |
| `preserve_position_increments` | `true` | `false` finds "The Beatles" for `b`, with an analyzer that removes "the" |
| `max_input_length` | 50 | How much of each text is read |

## Wait for the third letter

For a `completion` field, Edgewit reads every text that starts with the prefix. On 500,000 texts, one letter took 44 ms, three letters 1.7 ms and a
whole word 0.9 ms. A box that asks from the third letter on asks for the fast ones.

## Complete in a category or near a place

A field with `contexts` keeps each text for a category, a place, or both:

```json
PUT /cafes
{"mappings": {"properties": {
  "kind": {"type": "keyword"},
  "seek": {"type": "completion", "contexts": [
    {"name": "kind", "type": "category", "path": "kind"},
    {"name": "near", "type": "geo", "precision": 5}
  ]}
}}}

PUT /cafes/_doc/1?refresh=true
{"kind": "roastery", "seek": {"input": "Kaffa", "contexts": {"near": {"lat": 60.16, "lon": 24.94}}}}
```

`path` takes the category from another field; without it, `contexts` in the document name it. `precision` is the length
of a geohash, or a distance such as `"5km"`.

```json
POST /cafes/_search
{"suggest": {"box": {"prefix": "ka", "completion": {"field": "seek", "contexts": {
  "kind": [{"context": "roastery", "boost": 2}, "bar"],
  "near": {"lat": 60.17, "lon": 24.95}
}}}}}
```

A text comes up when it has one of the contexts, and `boost` multiplies its weight. A place covers its geohash cell and
the eight around it. A suggestion on such a field must name a context.
