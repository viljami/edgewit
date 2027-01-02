---
title: Search by meaning
description: Let Edgewit make the vectors, of documents while they come in and of each question, with the text_embedding processor and the neural query.
---

A search for "engine is overheating" should find the note "Motor too hot to touch after an hour". No word is the same, so it
takes a model: one that turns texts into vectors, close to each other when they mean the same.

Edgewit (22.7.0) asks the model for you, when a document comes in and when somebody searches. The parts are those of
OpenSearch's neural search plugin. [A `semantic` field](#one-field-that-does-it-all) needs the least; a pipeline with a vector field gives you every step. You need a model: [one that runs inside Edgewit](../models-inside-edgewit/), or [one that it calls](../models/); here its id is `embedder`, and its
vectors have 384 numbers.

## One field that does it all

Since 37.7.0 a field of the type `semantic` embeds its own text. It names the model, and that is the whole setup:

```sh
curl -X PUT localhost:9200/notes -H 'Content-Type: application/json' -d '{
  "settings": { "index.knn": true },
  "mappings": { "properties": { "note": { "type": "semantic", "model_id": "embedder" } } }
}'
curl -X POST 'localhost:9200/notes/_bulk?refresh=true' -H 'Content-Type: application/x-ndjson' -d '
{"index": {"_id": "1"}}
{"note": "Motor too hot to touch after an hour"}
{"index": {"_id": "2"}}
{"note": "Smoke alarm battery is low"}
'
curl localhost:9200/notes/_search -H 'Content-Type: application/json' -d '{
  "_source": ["note"],
  "query": { "neural": { "note": { "query_text": "engine is overheating" } } }
}'
```

`match`, `highlight` and the other queries for texts work on `note` as on any `text` field.

The embedding is in the object `note_semantic_info` beside the text, which Edgewit maps for you. What it holds depends on the model: a vector, or [words with weights](../sparse-search/). Edgewit reads that from the model, so a model behind a
connector has to say it when you register it:

```json
"model_config": {
  "model_type": "TEXT_EMBEDDING", "embedding_dimension": 384, "framework_type": "SENTENCE_TRANSFORMERS",
  "additional_config": { "space_type": "cosinesimil" }
}
```

A model that finds words has `"model_type": "SPARSE_ENCODING"` alone.

| Parameter | What it does |
|---|---|
| `model_id` | The model for documents, and for searches unless the next one is set |
| `search_model_id` | Another model for searches |
| `semantic_field_search_analyzer` | An analyzer that finds the words of a search in place of a model; for models that find words |
| `chunking` | `true` cuts long texts into parts, each with an embedding; a list names [the algorithms](#long-texts): `[{"algorithm": "delimiter", "parameters": {"delimiter": "."}}]` |
| `raw_field_type` | What the text itself is: `text` (default), `keyword`, `match_only_text`, `wildcard`, `token_count` or `binary`, with the parameters of that type |
| `skip_existing_embedding` | `true` keeps the embedding of a text that did not change. Default: `false` |
| `dense_embedding_config` | Parameters for the vector field, such as `method` or `compression_level` |
| `sparse_encoding_config` | Which words are kept: `prune_type` and `prune_ratio`. Default: those with at least a tenth of the highest weight |
| `semantic_info_field_name` | Another name for the object with the embedding |

`index.neural_search.semantic_ingest_batch_size` is how many documents go into one request to the model, 10 unless you set it. When a text cannot be embedded, its document fails, and so do those in the same request; the rest of the `_bulk` is
written.

To change the model, map the field again with the new `model_id` and write the documents again, for example with `_update_by_query`. A model of the other kind, or with vectors of another length, needs a new index.

Who adds such a field needs the permission `cluster:admin/opensearch/ml/models/get`.

## Make vectors while documents come in

The pipeline is for more control: one text in several vectors, another step before or after, or a vector field that you map yourself.


A pipeline with `text_embedding` puts the vector of one field into another:

```sh
curl -X PUT localhost:9200/_ingest/pipeline/embed -H 'Content-Type: application/json' -d '{
  "processors": [
    { "text_embedding": { "model_id": "embedder", "field_map": { "note": "note_vector" }, "batch_size": 32 } }
  ]
}'
curl -X PUT localhost:9200/notes -H 'Content-Type: application/json' -d '{
  "settings": { "index.knn": true, "index.default_pipeline": "embed" },
  "mappings": { "properties": {
    "note": { "type": "text" },
    "note_vector": { "type": "knn_vector", "dimension": 384, "space_type": "cosinesimil" }
  } }
}'
curl -X POST 'localhost:9200/notes/_bulk?refresh=true' -H 'Content-Type: application/x-ndjson' -d '
{"index": {"_id": "1"}}
{"note": "Motor too hot to touch after an hour"}
{"index": {"_id": "2"}}
{"note": "Smoke alarm battery is low"}
'
```

`dimension` has to be the length of the model's vectors.

| Option | What it does |
|---|---|
| `model_id` | The model |
| `field_map` | Which field gets the vector of which: `{"note": "note_vector"}`. For a field in an object, write `{"machine": {"note": "vector"}}`: the vector goes into the object |
| `batch_size` | How many documents go into one request to the model. Default: 1 |
| `skip_existing` | `true` keeps the vector of a text that the stored document already has. Default: `false` |

**Set `batch_size`.** Edgewit sends the texts of a `_bulk` to the model together, up to eight requests at a time, but with the
default each request has one document. 1,000 short notes and a model server that takes 100 ms for an answer:

| `batch_size` | Requests | The `_bulk` took |
|---|---|---|
| 1 | 1,000 | 14.6 s |
| 32 | 32 | 1.4 s |

When the model cannot be reached or refuses a text, that document fails, with the model's error, and the others are written.
`on_failure` or `ignore_failure` in the processor writes it without a vector instead.

## Ask in words

```sh
curl localhost:9200/notes/_search -H 'Content-Type: application/json' -d '{
  "_source": ["note"],
  "query": { "neural": { "note_vector": {
    "query_text": "engine is overheating", "model_id": "embedder", "k": 5
  } } }
}'
```

`neural` is a [`knn` query](../vector-search/) for the vector of `query_text`, so it takes the same options: `k` (default 10), or
`max_distance` or `min_score` in its place, a `filter` that chooses what to search, `boost`, and `rescore`. In a
[`hybrid` query](../vector-search/#words-and-meaning-in-one-search) beside a `match`, the words count too:

```json
{ "query": { "hybrid": { "queries": [
  { "match": { "note": "engine is overheating" } },
  { "neural": { "note_vector": { "query_text": "engine is overheating", "model_id": "embedder", "k": 50 } } }
] } } }
```

A search by [words that a model finds](../sparse-search/) also finds other words for the same thing, and needs no vectors.

To put the best of the hits first, let [a ranking model read them](../reranking/).

### Pictures

A model for texts and pictures puts both into the same space, so that words find a photo that nobody described. The processor
`text_image_embedding` (38.1.0) makes one vector of a text and its picture, which the document holds as base64:

```sh
curl -X PUT localhost:9200/_ingest/pipeline/photos -H 'Content-Type: application/json' -d '{
  "processors": [
    { "text_image_embedding": { "model_id": "images", "embedding": "photo_vector",
                                "field_map": { "text": "caption", "image": "photo" } } }
  ]
}'
```

A document may have only one of the two. `skip_existing` keeps the vector while both are the same. The query `neural` takes a picture
in `query_image`, alone or with `query_text`. Such a model works [behind a connector](../models/), for example Amazon Titan:
[one request](../set-up-in-one-go/) with `use_case=multimodal_search_with_bedrock_titan` sets up all of it. Map the field with the
pictures as `{"type": "text", "index": false}` or `binary`, since nobody searches for base64.

### Leave the model out of the query

A [search pipeline](../search-pipelines/) can name the model, so that an application does not have to know it:

```sh
curl -X PUT localhost:9200/_search/pipeline/meaning -H 'Content-Type: application/json' -d '{
  "request_processors": [ { "neural_query_enricher": { "default_model_id": "embedder" } } ]
}'
curl -X PUT localhost:9200/notes/_settings -H 'Content-Type: application/json' -d '{
  "index.search.default_pipeline": "meaning"
}'
```

`neural_field_default_id` names a model for each field: `{"note_vector": "embedder"}`. The question needs the model that made the
vectors of the field. When you change to another one, embed all documents again, for example with `_reindex` into a new index.

## Long texts

A model reads only so many words, and one vector for a whole manual says little. `text_chunking` cuts a text into parts, and
`text_embedding` then embeds each:

```json
{
  "processors": [
    { "text_chunking": {
      "algorithm": { "fixed_token_length": { "token_limit": 200, "overlap_rate": 0.2 } },
      "field_map": { "manual": "parts" }
    } },
    { "text_embedding": { "model_id": "embedder", "field_map": { "parts": "part_vectors" }, "batch_size": 8 } }
  ]
}
```

The vectors of a list are objects with the field `knn`, so map them as `nested`:

```json
{ "part_vectors": { "type": "nested", "properties": { "knn": { "type": "knn_vector", "dimension": 384 } } } }
```

and search them there. A document is found by its nearest part:

```json
{ "query": { "nested": { "path": "part_vectors", "query": {
  "neural": { "part_vectors.knn": { "query_text": "how to change the filter", "model_id": "embedder", "k": 5 } }
} } } }
```

| `algorithm` | Cuts | Options |
|---|---|---|
| `fixed_token_length` | after a number of words | `token_limit` (384), `overlap_rate` (0 to 0.5), `tokenizer` (`standard`, `letter`, `lowercase`, `whitespace`, `uax_url_email`, `classic`, `thai`) |
| `fixed_char_length` | after a number of characters | `char_limit` (2048), `overlap_rate` |
| `delimiter` | after each `delimiter` | `delimiter` (an empty line) |

A document gets at most `max_chunk_limit` parts, 100 unless you say otherwise; the last part has the rest. `-1` is no limit.

## Who may do what

A user whose writes or searches ask a model needs `cluster:admin/opensearch/ml/predict` on the cluster, besides the permissions for
the index.

## How often it is used

Each node can count how often the processors and queries of neural search run. Turn it on first:

```sh
curl -X PUT localhost:9200/_cluster/settings -H 'content-type: application/json' -d '
{ "persistent": { "plugins.neural_search.stats_enabled": true } }'
curl 'localhost:9200/_plugins/_neural/stats/neural_query_requests,text_embedding_executions?include_metadata=true'
```

```json
{
  "_nodes": { "total": 1, "successful": 1, "failed": 0 },
  "cluster_name": "edgewit",
  "info": {},
  "all_nodes": {
    "query": { "neural": { "neural_query_requests": {
      "value": 42, "stat_type": "timestamped_event_counter", "trailing_interval_value": 7, "minutes_since_last_event": 0
    } } },
    "processors": { "ingest": { "text_embedding_executions": { "value": 1200, … } } }
  },
  "nodes": { … }
}
```

`trailing_interval_value` is how often it ran in the last five full minutes. `info` says how many processors of each kind your
pipelines have. Without names you get everything. The counts start at zero when a node starts, and are forgotten when you turn them off.
To read them takes the permission `cluster:admin/neural_stats_action`.

## Limits

- **An `update` in a `_bulk` runs no pipeline** when it has a `doc` alone, so the old vector stays. `_update` makes a new one
  (33.0.0). See [Pipelines and updates](../ingestion/#pipelines-and-updates).
- `skip_existing` looks for the stored document on the node that runs the pipeline. In a cluster it asks the model again when the
  document is on another node.
- The vectors take disk and each search reads them: see [how large vectors are](../vector-search/).
- `neural` does not work in the filter of an alias, in a [saved search](../saved-searches/) or in `filter_query`.
