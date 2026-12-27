---
title: Several fields at once
description: Search the title, the body and the tags of a document together, and say how many of the words must be there.
---

A text about cold porridge may say "cold" in its title and "porridge" in its body. Three queries look into both fields. They differ in what counts:

| Query | A document is as good as |
|---|---|
| `multi_match` (`best_fields`) | its best field |
| `multi_match` (`cross_fields`) | the best field of each word |
| `combined_fields` (16.2.0) | one text made of all its fields |

```bash
curl -X PUT 'localhost:9200/dishes' -H 'content-type: application/json' -d '{
  "mappings": {"properties": {"title": {"type": "text"}, "body": {"type": "text"}}}
}'
curl -X POST 'localhost:9200/dishes/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {"_id": "1"}}
{"title": "Cold breakfasts", "body": "Oat porridge, left in the fridge over night"}
{"index": {"_id": "2"}}
{"title": "Porridge", "body": "Stir the porridge until it is thick"}
{"index": {"_id": "3"}}
{"title": "Cold soup", "body": "Blend cucumbers and yoghurt"}
'
```

## As if they were one

```json
POST /dishes/_search
{"query": {"combined_fields": {
  "query": "cold porridge",
  "fields": ["title^2", "body"],
  "operator": "and"
}}}
```

The hit is `1`: each word is in one of the fields. `title^2` counts the title as if it were written twice. A weight is 1 or more.

How often a word is there, how long the text is, and how rare the word is come from all the fields together. So a word in both title and body counts more than in one, which the other
two queries only add with a `tie_breaker`.

The fields must be `text`, with the same analyzer for searches, and either all or none with `norms`.

## How many of the words

`minimum_should_match` asks for a number of words, here and in `match`, `multi_match`, `query_string` and `bool`:

| Value | Of 3 words | Of 10 words |
|---|---|---|
| `2` | 2 | 2 |
| `-1` | 2: one may be missing | 9 |
| `75%` | 2 | 7 |
| `-25%` | 3: less than one word may be missing | 8 |
| `2<70%` | 2: up to two words, all; for more, 70 % | 7 |
| `2<-25% 9<-3` | 3 | 7 |

The last two are conditions, which Edgewit reads since 16.2.0. Before, they asked for one word only. A value that is no number is a 400 since 17.0.0.

## Exact words in quotes

A field with the `english` analyzer finds "foxes" for "fox". A second field inside it keeps the words as they are, and
`quote_field_suffix` sends whatever stands in quotes there (since 21.0.0):

```bash
curl -X PUT 'localhost:9200/tales' -H 'content-type: application/json' -d '{
  "mappings": {"properties": {"title": {
    "type": "text", "analyzer": "english", "fields": {"exact": {"type": "text"}}
  }}}
}'
curl -X POST 'localhost:9200/tales/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {"_id": "1"}}
{"title": "The fox and the grapes"}
{"index": {"_id": "2"}}
{"title": "Foxes and hounds"}
'
```

```json
POST /tales/_search
{"query": {"simple_query_string": {
  "query": "\"foxes\"",
  "fields": ["title"],
  "quote_field_suffix": ".exact"
}}}
```

With the quotes the only hit is `2`, without them both are. `query_string` has the parameter too. A field without one of
that ending is searched as it is.
