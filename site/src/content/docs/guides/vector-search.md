---
title: Vector search
description: Keep embeddings in knn_vector fields and find the nearest ones with the knn query, exactly and in little memory.
---

An embedding model turns a text or a picture into a list of numbers, a vector, so that things that mean the same get
vectors close to each other. Edgewit keeps such vectors in `knn_vector` fields and finds the nearest ones with
OpenSearch's `knn` query (12.1.0). You make the vectors yourself, with any model, for the documents and for the query.

## Create an index

```bash
curl -X PUT 'localhost:9200/articles' -H 'content-type: application/json' -d '{
  "settings": {"index.knn": true},
  "mappings": {"properties": {
    "title": {"type": "text"},
    "lang": {"type": "keyword"},
    "embedding": {"type": "knn_vector", "dimension": 3, "space_type": "cosinesimil"}
  }}
}'
curl -X POST 'localhost:9200/articles/_bulk?refresh=true' -H 'content-type: application/x-ndjson' -d '
{"index": {"_id": "1"}}
{"title": "How to bake bread", "lang": "en", "embedding": [0.9, 0.1, 0.2]}
{"index": {"_id": "2"}}
{"title": "Leivän leipominen", "lang": "fi", "embedding": [0.8, 0.2, 0.2]}
{"index": {"_id": "3"}}
{"title": "Changing a tyre", "lang": "en", "embedding": [0.1, 0.9, 0.4]}
'
```

`dimension` is how many numbers your model gives, 16,000 at most. Without `index.knn: true` the field is kept and shown,
and the `knn` query refuses it. A vector may also be sent as the bytes of its `float`s in base64, lowest byte first, which
is shorter and faster to read.

## Find the nearest

```bash
curl -X POST 'localhost:9200/articles/_search' -H 'content-type: application/json' -d '{
  "_source": ["title"],
  "query": {"knn": {"embedding": {"vector": [0.85, 0.15, 0.2], "k": 2}}}
}'
```

`k` is how many to find on each shard. In its place, `max_distance` or `min_score` finds everything near enough.

**Filter first.** A `filter` inside the `knn` chooses the documents to search, so you still get `k` of them, and the search
gets faster:

```json
{"query": {"knn": {"embedding": {
  "vector": [0.85, 0.15, 0.2], "k": 2, "filter": {"term": {"lang": "en"}}
}}}}
```

A `filter` in a `bool` around the `knn` comes after it: of the `k` nearest, it removes those that do not fit.
[Document-level security](../users-and-roles/#document--and-field-level-security) comes first: the search looks only at the
documents that the user may see.

**With words too.** A `bool` with a `knn` and a `match` in `should` adds both scores. `boost` weighs them:

```json
{"query": {"bool": {"should": [
  {"knn": {"embedding": {"vector": [0.85, 0.15, 0.2], "k": 10, "boost": 5}}},
  {"match": {"title": "bread"}}
]}}}
```

## Several vectors for a document

A long text gives better answers when each of its parts has a vector of its own. Keep them in a `nested` field:

```bash
curl -X PUT 'localhost:9200/books' -H 'content-type: application/json' -d '{
  "settings": {"index.knn": true},
  "mappings": {"properties": {
    "title": {"type": "text"},
    "parts": {"type": "nested", "properties": {
      "text": {"type": "text"},
      "embedding": {"type": "knn_vector", "dimension": 3, "space_type": "cosinesimil"}
    }}
  }}
}'
curl -X POST 'localhost:9200/books/_search' -H 'content-type: application/json' -d '{
  "query": {"nested": {
    "path": "parts",
    "query": {"knn": {"parts.embedding": {"vector": [0.85, 0.15, 0.2], "k": 2}}},
    "inner_hits": {"_source": ["parts.text"]}
  }}
}'
```

`k` counts documents, each found and scored by its nearest part, and `inner_hits` shows that part. With
`"expand_nested_docs": true` every part of the documents found counts, and `score_mode` puts the scores together.

## Score any query by nearness

`script_score` with the script `knn_score` finds what its `query` finds, and scores it by a vector. `space_type` may be
another than the mapping's, and the index needs no `index.knn`:

```json
{"query": {"script_score": {
  "query": {"match": {"title": "bread"}},
  "script": {"lang": "knn", "source": "knn_score", "params": {
    "field": "embedding", "query_value": [0.85, 0.15, 0.2], "space_type": "cosinesimil"
  }}
}}}
```

A document without a vector scores 0. `min_score` leaves out those that score less. Other scripts, such as those in
`painless`, are refused.

## Choose how nearness is measured

| `space_type` | Nearest is | Score |
|---|---|---|
| `l2` (default) | the smallest distance | 1 / (1 + distance²) |
| `cosinesimil` | the most alike direction | (1 + cosine) / 2 |
| `innerproduct` | the largest product | product + 1, or 1 / (1 - product) below 0 |
| `hamming` (default of `binary`) | the fewest different bits | 1 / (1 + bits) |

Take the one that your model's page names. When its vectors all have the length 1, `innerproduct` gives the order of
`cosinesimil` in less time.

## Make it smaller and faster

Edgewit compares the query with every vector that the filter lets through. So the answer is the true nearest, writes
stay as fast as without vectors, and no memory is set aside: vectors are read from the disk through the system's file cache.
The price is time that grows with the number of vectors and their dimensions.

One search for the 10 nearest of 100,000 vectors with 384 dimensions, in one shard, on one core of a 2.3 GHz Xeon server
with the files in the cache. A Raspberry Pi has slower cores, so measure on yours:

| `data_type` | All documents | With a filter that leaves 10 % | On disk, `_source` included |
|---|---|---|---|
| `float` | 39 ms | 5 ms | 310 MB |
| `float`, `"mode": "on_disk"` | 9 ms | 3 ms | 315 MB |
| `half_float` | 29 ms | 4 ms | 233 MB |
| `byte` | 16 ms | 3 ms | 79 MB |
| `binary` (48 bytes) | 12 ms | 2 ms | 12 MB |

What helps:

- **`"mode": "on_disk"`** on the field, for large collections and small devices. Edgewit then also keeps a sketch of each
  vector, one bit for each number, compares those, and compares in full only the best 10 for each that you ask for (100 at
  least). A search reads about a twenty-fifth of the bytes, which counts most when the vectors do not fit in memory. It
  finds nearly all of the true nearest: 99.6 % of the first 10 in our test with 23,000 English sentences. For more, raise
  `"rescore": {"oversample_factor": 20}` in the query. It works with `float`, in the spaces `l2`, `cosinesimil` and
  `innerproduct`.

- **Filter inside the `knn`** when you can: half the documents take half the time.
- **`"data_type": "half_float"`** takes half the space and keeps about three digits, enough for most models.
- **`"data_type": "byte"`** takes a quarter, for models that give whole numbers from -128 to 127.
- **`"data_type": "binary"`** keeps one bit for each dimension, for models that give bits: `dimension` is a multiple of 8,
  and a vector is a list of bytes.
- **Fewer dimensions.** Many models allow the first 256 or 512 numbers alone.
- **More shards** search at the same time, on several cores or nodes. `k` is then for each of them.
- **Leave vectors out of the answer** with `"_source": {"excludes": ["embedding"]}`.

## Words and meaning in one search

"Pump leaks code E47" should find the note with the code, and also the puddle that nobody gave a code. Since 22.5.0, `hybrid`
runs both searches and joins their scores:

```sh
curl 'localhost:9200/notes/_search' -H 'Content-Type: application/json' -d '{
  "query": { "hybrid": { "queries": [
    { "match": { "text": "pump leaks code E47" } },
    { "knn": { "meaning": { "vector": [0.9, 0.2, 0.1], "k": 10 } } }
  ] } },
  "search_pipeline": { "phase_results_processors": [
    { "normalization-processor": { "combination": { "parameters": { "weights": [0.3, 0.7] } } } }
  ] }
}'
```

Here the words count for 0.3 and the meaning for 0.7. A `bool` would add the raw scores: those of words have no upper end, a
vector's stop at 1, so the words win.

How the scores are joined belongs to a [search pipeline](../search-pipelines/#join-the-scores-of-a-hybrid), which can be the
default of the index. The query itself takes:

| | |
|---|---|
| `queries` | One to five, of any kind |
| `filter` | One query that all of them keep to. The nearest vectors are the nearest of what it leaves |
| `weights` | One for each query, together 1. They count before those of the pipeline |
| `pagination_depth` | How many hits each query gives on a shard. Needed with `from`, up to 10,000. Without it, `size` |

`hybrid` is the whole query of a search, not a clause in another one. Total and aggregations count what any of the queries
finds. A query that scores a document 0 does not find it, so a `bool` needs more than a `filter`.

## Words with weights

A sparse model turns a text into words with weights, and adds words that the text lacks: a note on *sneakers* also gets some of
*shoe*. Keep them in a [`rank_features`](../mappings/#numbers-to-rank-by) field. Since vNEXT, `neural_sparse` finds them by the
words of a question:

```sh
curl -X PUT 'localhost:9200/shop' -H 'Content-Type: application/json' -d '{
  "mappings": { "properties": { "words": { "type": "rank_features" } } }
}'
curl -X PUT 'localhost:9200/shop/_doc/1?refresh=true' -H 'Content-Type: application/json' -d '{
  "text": "Red sneakers", "words": { "sneaker": 2.5, "shoe": 1.5, "red": 1 }
}'
curl 'localhost:9200/shop/_search' -H 'Content-Type: application/json' -d '{
  "query": { "neural_sparse": { "words": {
    "query_tokens": { "shoe": 2, "running": 0.5 }
  } } }
}'
```

The sneakers score 3: 2 × 1.5 for *shoe*, and nothing for *running*. A weight in the question is above 0 and at most 64.

Your application asks the model for the words of documents and questions. For questions, an analyzer can do instead: with
`"query_text": "shoe running", "analyzer": "standard"` each word weighs 1.

A question with many light words finds most of the index. The [search pipeline](../search-pipelines/) processor
`neural_sparse_two_phase_processor` looks for the heavy ones, and adds the others to the score of the best hits only:

```json
{ "request_processors": [ { "neural_sparse_two_phase_processor": {
  "two_phase_parameter": { "prune_ratio": 0.4, "expansion_rate": 5 }
} } ] }
```

Heavy is a word with at least 0.4 of the heaviest weight, and for 10 hits the best 50 are scored again. A document with light
words alone is not found, so totals are smaller. `prune_type` chooses otherwise: `top_k`, `alpha_mass`, `abs_value` or `none`.

## Coming from OpenSearch

Mappings and queries work unchanged. What tunes OpenSearch's graphs (`method`, `engine`,
`method_parameters` and the settings `index.knn.*`) is checked and shown, and changes nothing, as there is no graph.
`mode: on_disk`, `compression_level` from `8x` and `rescore.oversample_factor` work as above. Trained models (`model_id`, the method `ivf`) are refused, `neural` queries are not there, and `neural_sparse` takes no `model_id`. In a
cluster, upgrade every node before you create an index with vectors: older ones cannot open it.
