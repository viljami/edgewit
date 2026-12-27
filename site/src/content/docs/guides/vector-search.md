---
title: Vector search
description: Keep embeddings in knn_vector fields and find the nearest ones with the knn query, exactly and in little memory.
---

An embedding model turns a text or a picture into a list of numbers, a vector, so that things that mean the same get
vectors close to each other. Edgewit keeps such vectors in `knn_vector` fields and finds the nearest ones with
OpenSearch's `knn` query (12.1.0). You can make the vectors yourself, with any model, for the documents and for the
query, or have [Edgewit ask a model](../semantic-search/) for both (22.7.0).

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

### Warm up after a restart

After a restart the first search reads the vectors from the disk. To have that done before a user waits for it, warm the index
up (23.9.0):

```bash
curl "localhost:9200/_plugins/_knn/warmup/articles"
```

```json
{"_shards": {"total": 1, "successful": 1, "failed": 0}}
```

The vectors then stay in the system's file cache as long as nothing else needs the memory.
`POST /_plugins/_knn/clear_cache/{index}` answers as OpenSearch does and has nothing to do.

### Count the searches

`_plugins/_knn/stats` tells how often the shards of each node searched vectors since it started (25.5.0):

```bash
curl "localhost:9200/_plugins/_knn/stats/knn_query_requests,knn_query_with_filter_requests?filter_path=nodes"
```

```json
{"nodes": {"Zx3…": {"knn_query_requests": 120, "knn_query_with_filter_requests": 45}}}
```

It has all the names of OpenSearch's plugin. Those about native graphs and remote builds stay at 0, because Edgewit has
none.

## Trained models

In OpenSearch, the methods `ivf` and `pq` have to see vectors before they can index any. You train a model with the vectors of one
index, and the fields of others name it. The same requests work here (25.9.0), so a setup that trains first needs no change:

```bash
curl -X POST 'localhost:9200/_plugins/_knn/models/articles-v1/_train' -H 'content-type: application/json' -d '{
  "training_index": "articles",
  "training_field": "embedding",
  "dimension": 3,
  "method": {"name": "ivf", "engine": "faiss", "space_type": "innerproduct", "parameters": {"nlist": 3}}
}'
curl 'localhost:9200/_plugins/_knn/models/articles-v1?filter_path=state,error'
curl -X PUT 'localhost:9200/archive' -H 'content-type: application/json' -d '{
  "settings": {"index.knn": true},
  "mappings": {"properties": {"embedding": {"type": "knn_vector", "model_id": "articles-v1"}}}
}'
```

```json
{"state": "created", "error": ""}
```

Edgewit compares every vector, so there is nothing to learn: the model keeps the dimension, the type, the space and the
compression that you asked for. That has consequences:

- **Training is over when the answer comes.** The state is `created`, or `failed` if there are fewer vectors than `nlist`. A script that
  polls for `training` to end sees the end at once.
- **Results are exact.** `nlist` and `nprobes` are checked and shown, and make a search neither faster nor worse.
- **An encoder that saves 8 times or more** (`pq`, or `sq` with 4 bits or fewer) gives the fields sketches, as
  `compression_level` does.
- **Models of OpenSearch don't come along.** Train them again under the same `model_id`.
- **A restored index needs its model.** Restore the snapshot with `"include_global_state": true`, or train the model first.
- **A model stays while a field names it.** Meanwhile, `DELETE` is a 409.

If you start with Edgewit, give the field its `dimension` and leave the model out. You get the same results.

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

## Coming from OpenSearch

Mappings and queries work unchanged. What tunes OpenSearch's graphs (`method`, `engine`,
`method_parameters` and the settings `index.knn.*`) is checked and shown, and changes nothing, as there is no graph.
`mode: on_disk`, `compression_level` from `8x` and `rescore.oversample_factor` work as above. In a
cluster, upgrade every node before you create an index with vectors: older ones cannot open it.
