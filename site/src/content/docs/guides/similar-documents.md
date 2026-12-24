---
title: Similar documents
description: Find documents like the one on the screen, or like a text, with more_like_this.
---

A reader has finished a recipe. What else is like it? `more_like_this` (16.3.0) takes the words that tell this document from the others, and searches for them:

```bash
curl -X PUT 'localhost:9200/recipes' -H 'content-type: application/json' -d '{
  "mappings": {"properties": {"title": {"type": "text"}, "steps": {"type": "text"}, "tags": {"type": "keyword"}}}
}'
curl -X POST 'localhost:9200/recipes/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {"_id": "1"}}
{"title": "Rye bread", "steps": "Knead rye flour, water and sourdough, then bake", "tags": ["bread"]}
{"index": {"_id": "2"}}
{"title": "Rye crackers", "steps": "Roll rye flour and water thin, then bake", "tags": ["snack"]}
{"index": {"_id": "3"}}
{"title": "Tomato soup", "steps": "Simmer tomatoes, water and salt", "tags": ["soup"]}
{"index": {"_id": "4"}}
{"title": "Sourdough pancakes", "steps": "Fry sourdough and milk", "tags": ["breakfast"]}
'
```

```json
POST /recipes/_search
{"query": {"more_like_this": {
  "fields": ["title", "steps"],
  "like": {"_id": "1"},
  "min_term_freq": 1,
  "min_doc_freq": 1
}}}
```

The hit is `2`, which shares seven words with the bread. The bread itself is left out; `"include": true` keeps it.

## What to like

`like` takes one of these, or a list of them:

| `like` | Finds documents like |
|---|---|
| `"rye flour and sourdough"` | this text |
| `{"_id": "1"}` | a document of the index that is searched |
| `{"_index": "books", "_id": "7", "routing": "a"}` | a document of another index |
| `{"doc": {"steps": "Bake the rye"}}` | a document that is only in the request |

`unlike` takes the same, and removes its words from those of `like`.

A document is read with the rights of the user who searches. One that the user may not read adds no words.

## Which words count

A word is chosen when it is often in what you like and rare in the index. The defaults suit long texts in an index of thousands of documents. With short texts or few documents they choose
nothing, and nothing is found, so lower `min_term_freq` and `min_doc_freq` first:

| Parameter | Default | A word is chosen only |
|---|---|---|
| `min_term_freq` | 2 | if it is this many times in what you like |
| `min_doc_freq` | 5 | if this many documents have it |
| `max_doc_freq` | none | if no more documents have it |
| `min_word_length`, `max_word_length` | none | if it is this long |
| `stop_words` | none | if it is not in this list |
| `max_query_terms` | 25 | if it is among this many that tell most |

A document must have 30 % of the chosen words. `minimum_should_match` [asks for more or fewer](../several-fields/#how-many-of-the-words). `boost_terms` lets a word that tells more
score more.

Every shard counts its own documents, so two shards may choose different words. An index with one shard is the most predictable.

`fields` are `text` or `keyword`. A text in `like` is split into words as the first of them is.
