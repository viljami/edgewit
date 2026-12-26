---
title: Saved searches and alerts
description: Keep queries in an index with a percolator field, and ask which of them a new document matches.
---

A flat goes on the market. Somebody saved a search for "balcony, Helsinki, up to 1,200", and wants to hear of it. With a `percolator`
field (14.13.0) the searches are the documents, and the flat is the question.

```bash
curl -X PUT 'localhost:9200/searches' -H 'content-type: application/json' -d '{
  "mappings": {"properties": {
    "search": {"type": "percolator"}, "user": {"type": "keyword"},
    "text": {"type": "text"}, "city": {"type": "keyword"}, "rent": {"type": "integer"}
  }}
}'
curl -X POST 'localhost:9200/searches/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {"_id": "1"}}
{"user": "aino", "search": {"bool": {"must": {"match": {"text": "balcony"}}, "filter": [{"term": {"city": "Helsinki"}}, {"range": {"rent": {"lte": 1200}}}]}}}
{"index": {"_id": "2"}}
{"user": "ben", "search": {"match_phrase": {"text": "sea view"}}}
{"index": {"_id": "3"}}
{"user": "aino", "search": {"term": {"city": "Turku"}}}
'
```

The mapping names the fields of the flats beside the field of the searches: a query on a field that it does not have is refused when it is
saved, so a typing error shows at once.

## Searches for fields that nobody has mapped

When people may search for anything, a refusal is the wrong answer. Create the index with
`"settings": {"index.percolator.map_unmapped_fields_as_text": true}` (20.3.0), and a query on an unknown field is saved as one on `text`:

```json
PUT /searches/_doc/4
{"user": "ben", "search": {"match": {"heating": "geothermal"}}}
```

It finds a flat with `"heating": "Geothermal, own well"`. The flat is read as if it were indexed, so its strings have words and its numbers
do not, and with `dynamic: false` it has only the mapped fields.

Use `match` or `match_phrase` on such fields. A `term`, `terms`, `prefix`, `wildcard`, `fuzzy` or `range` finds nothing there by itself, as in
OpenSearch; map the field when you need one.

## Ask with a document

```json
POST /searches/_search
{"query": {"percolate": {"field": "search", "document": {
  "text": "Two rooms with a balcony and a sea view", "city": "Helsinki", "rent": 1150
}}}}
```

The hits are the searches `1` and `2`. The flat itself is not stored, and fields it has beyond the mapping are left alone.

- **Who to tell:** `"aggs": {"users": {"terms": {"field": "user"}}}` counts the searches of each user.
- **Only some searches:** put `percolate` in a `bool` beside a `filter` on `user`.
- **Without scores:** in a `filter`, `percolate` stops at a yes or no.

## Many documents at once

```json
POST /searches/_search
{"query": {"percolate": {"field": "search", "documents": [
  {"text": "Studio, sea view", "city": "Turku", "rent": 700},
  {"text": "Balcony to the yard", "city": "Helsinki", "rent": 900}
]}}, "highlight": {"fields": {"text": {}}}}
```

Each hit says in `fields._percolator_document_slot` which documents it matches, counted from 0: `[0]` for the searches `2` and `3`, `[1]` for
the search `1`. `highlight` marks the words in the documents, under the number and the field: `"0_text": ["Studio, <em>sea</em> <em>view</em>"]`.

A document that is in an index already is named instead: `{"field": "search", "index": "flats", "id": "17"}`, with `routing` and `version` where
it needs them. The user must be allowed to read it.

## What makes it fast

Edgewit keeps with each saved query the words it cannot do without, and tries a document only on the queries whose words it has. A word
comes from `term`, `terms`, `match`, `match_phrase` and what is made of them, on `text`, `keyword`, whole numbers and booleans.

| Saved searches | One document |
|---|---|
| 100,000 of two words, a city and a highest rent | 5 ms |
| 10,000 of a highest rent alone | 33 ms |

A saved query without such a word, such as a `range` alone, is tried with every document. Give it a `term` in a `filter` where you can.
