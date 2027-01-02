---
title: The words of a document
description: List the words that Edgewit indexed for a document, with their places and counts. Find out why a search misses, and which words set a document apart.
---

A search finds words, not text. `_termvectors` lists the words of one document, so you see what a search can find. Since 14.5.0 it
answers as OpenSearch does.

## Why does this search miss?

A support desk keeps its tickets in `tickets`. Ticket 1 says "The printer in the office jams on thick paper", and a search for `jam` does not find
it. Look at its words:

```sh
curl 'localhost:9200/tickets/_termvectors/1?fields=text&field_statistics=false&pretty'
```

```json
{
  "_index": "tickets",
  "_id": "1",
  "_version": 1,
  "found": true,
  "took": 1,
  "term_vectors": {
    "text": {
      "terms": {
        "jams": {
          "term_freq": 1,
          "tokens": [{ "position": 5, "start_offset": 26, "end_offset": 30 }]
        }
      }
    }
  }
}
```

The index has `jams` and no `jam` (the other seven words are left out here). An analyzer that stems would have stored `jam`. Try one without changing the
index:

```sh
curl 'localhost:9200/tickets/_termvectors/1' -H 'Content-Type: application/json' -d '{
  "fields": ["text"],
  "per_field_analyzer": { "text": "english" }
}'
```

Now the list has `jam`. [Mappings](../mappings/) shows how to give the field that analyzer.

## Which words set it apart?

Every ticket mentions the office. `filter` scores each word by how often the ticket has it and how few others do, and keeps the best:

```sh
curl 'localhost:9200/tickets/_termvectors/1' -H 'Content-Type: application/json' -d '{
  "fields": ["text"],
  "term_statistics": true,
  "filter": { "max_num_terms": 3, "min_word_length": 4 }
}'
```

`term_statistics` adds `doc_freq`, the number of documents with the word, and `ttf`, how often they have it in all. Both count one shard, and
deleted documents until their segment is merged.

| In `filter` | Keeps |
|---|---|
| `max_num_terms` | The best words of each field, 25 if not given |
| `min_term_freq`, `max_term_freq` | Words this frequent in the document |
| `min_doc_freq`, `max_doc_freq` | Words in this many documents |
| `min_word_length`, `max_word_length` | Words of this length |

## A text that is not stored

Send it as `doc`. The mapping of the index splits it, and nothing is written:

```sh
curl 'localhost:9200/tickets/_termvectors' -H 'Content-Type: application/json' -d '{
  "doc": { "text": "Printer, printer!" }
}'
```

`printer` comes back once, with a `term_freq` of 2.

## Several documents

```sh
curl 'localhost:9200/tickets/_mtermvectors' -H 'Content-Type: application/json' -d '{
  "ids": ["1", "2"],
  "parameters": { "fields": ["text"], "positions": false, "offsets": false }
}'
```

`docs` in place of `ids` names an `_index` and other parameters for each document. A missing index is an error of its
document alone; a closed one fails the whole request (28.4.0).

## Who may ask

A role needs `indices:data/read/tv` on the index, and `indices:data/read/mtv` on the cluster for several documents. A user whose
[role hides documents or fields](../users-and-roles/) gets the words of what the role shows (vNEXT). `term_statistics` is a
403 if the role hides documents, because its counts include them.
