---
title: Search as you type
description: Complete what people type in a search box with the completion field type and its suggester.
---

A `completion` field keeps whole texts that a search box can offer. The suggester of the same name (vNEXT) finds those
that start with what was typed, the highest weight first.

## Offer texts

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

Edgewit reads every text that starts with the prefix. On 500,000 texts, one letter took 44 ms, three letters 1.7 ms and a
whole word 0.9 ms. A box that asks from the third letter on asks for the fast ones.

Not here yet: `contexts`, which limit the texts to a category or a place.
