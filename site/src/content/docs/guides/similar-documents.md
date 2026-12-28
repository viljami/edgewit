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

A document is read with the rights of the user who searches. One that the user may not read adds no words, nor does one of a missing index. One of a closed index is a 400 (28.4.0).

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

## Near copies

Since 19.7.0. A news site gets the same story three times, with a word changed. `more_like_this` on the words also finds every other story about the bridge. To find only the copies, index a second field with
the `min_hash` of three words in a row:

```bash
curl -X PUT 'localhost:9200/news' -H 'content-type: application/json' -d '{
  "settings": {"analysis": {
    "filter": {
      "three_words": {"type": "shingle", "min_shingle_size": 3, "max_shingle_size": 3, "output_unigrams": false},
      "smallest": {"type": "min_hash", "bucket_count": 64}
    },
    "analyzer": {"copies": {"tokenizer": "standard", "filter": ["lowercase", "three_words", "smallest"]}}
  }},
  "mappings": {"properties": {
    "text": {"type": "text", "fields": {"copies": {"type": "text", "analyzer": "copies"}}}
  }}
}'
curl -X POST 'localhost:9200/news/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {"_id": "1"}}
{"text": "The harbour bridge closes on Monday for repairs that take until spring, the city said on Friday. Buses take the tunnel, and cyclists get a ferry every ten minutes."}
{"index": {"_id": "2"}}
{"text": "The harbour bridge closes on Monday for repairs that take until summer, the city said on Friday. Buses take the tunnel, and cyclists get a ferry every ten minutes."}
{"index": {"_id": "3"}}
{"text": "Cyclists get a ferry when the bridge closes: the city said on Friday that repairs take until spring, and that buses use the harbour tunnel from Monday."}
'
```

```json
POST /news/_search
{"query": {"more_like_this": {
  "fields": ["text.copies"],
  "like": {"_id": "1"},
  "min_term_freq": 1,
  "min_doc_freq": 1,
  "max_query_terms": 64,
  "minimum_should_match": "50%"
}}}
```

The hit is `2`. On `text`, the same query finds `3` too.

The filter hashes every three words, sorts the hashes into 64 ranges, and keeps the smallest of each. However long the text is, it adds at most 64 tokens to the index, and two texts share about as many of them as they
share runs of three words. `minimum_should_match` is that share.

| Setting | Default | |
|---|---|---|
| `bucket_count` | 512 | Ranges. More of them measure the share more closely |
| `hash_count` | 1 | How many times each word is hashed, each time into ranges of its own |
| `hash_set_size` | 1 | Hashes kept in each range |
| `with_rotation` | `true` with more than one range | An empty range takes the hash of the next |

The three numbers multiplied may be 16,384 at most. Ask with `more_like_this`, not with `match`: all hashes stand at one position, and `match` takes them for one word, so one in common is enough.
