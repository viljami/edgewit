---
title: Rank with a model
description: Put the best answer first. A model reads the question together with each of the first hits, and the rerank processor sorts them by its scores.
---

Somebody asks "I forgot my password". A search by words finds three texts with "password" in them. Which one helps?

A ranking model (a *cross-encoder*) reads the question and one text together, and says how well the text answers it. That is
slower than a search, so it gets the first ten or twenty hits only, and puts them in order. In Edgewit (22.7.0) that is the
`rerank` processor of a [search pipeline](../search-pipelines/), as in OpenSearch.

## Get a ranking model

One that Edgewit runs itself, from OpenSearch's
[list of cross-encoders](https://docs.opensearch.org/latest/ml-commons-plugin/pretrained-models/#cross-encoders), once
[models have memory](../models-inside-edgewit/#give-models-memory):

```sh
curl -X POST 'localhost:9200/_plugins/_ml/models/_register?deploy=true' -H 'Content-Type: application/json' -d '{
  "model_id": "ranker",
  "name": "huggingface/cross-encoders/ms-marco-MiniLM-L-6-v2",
  "function_name": "TEXT_SIMILARITY",
  "version": "1.0.2",
  "model_format": "ONNX"
}'
```

Or one that [Edgewit calls](../models/): a connector with `connector.pre_process.cohere.rerank` and
`connector.post_process.cohere.rerank` works with Cohere's reranker and the many servers with its API.

Try it with a question and some texts:

```sh
curl -X POST localhost:9200/_plugins/_ml/_predict/text_similarity/ranker -H 'Content-Type: application/json' -d '{
  "query_text": "I forgot my password",
  "text_docs": ["Choose Send me a link to set a new password.", "The password of the wifi is on the fridge."]
}'
```

Each text gets a score. How large it is depends on the model; only the order counts.

## Rank the hits

The pipeline names the model and the fields that it reads:

```sh
curl -X PUT localhost:9200/_search/pipeline/best-first -H 'Content-Type: application/json' -d '{
  "response_processors": [ { "rerank": {
    "ml_opensearch": { "model_id": "ranker" },
    "context": { "document_fields": ["title", "text"] }
  } } ]
}'
```

The search says in `ext` what the question is:

```sh
curl 'localhost:9200/help/_search?search_pipeline=best-first' -H 'Content-Type: application/json' -d '{
  "size": 20,
  "query": { "match": { "text": "I forgot my password" } },
  "ext": { "rerank": { "query_context": { "query_text": "I forgot my password" } } }
}'
```

The hits come back in the order of the model, with its scores as `_score`. The model sees the hits of the answer, so `size` is how
many it ranks. To rank 50 and show 10, add `oversample` and `truncate_hits`:

```json
{
  "request_processors": [ { "oversample": { "sample_factor": 5 } } ],
  "response_processors": [
    { "rerank": { "ml_opensearch": { "model_id": "ranker" }, "context": { "document_fields": ["text"] } } },
    { "truncate_hits": {} }
  ]
}
```

It works after any search: by words, [by meaning](../semantic-search/), or a
[`hybrid` of both](../vector-search/#words-and-meaning-in-one-search), which finds the most candidates.

### Say the question once

`query_text_path` points to the question in the search, so that nobody has to write it twice:

```json
{ "ext": { "rerank": { "query_context": { "query_text_path": "query.match.text.query" } } } }
```

The path is one in the long form of the query: `{"match": {"text": "I forgot"}}` has its text at `query.match.text.query`. Numbers
choose from a list: `query.hybrid.queries.0.match.text.query`. The text of a `neural` query cannot be reached, as in OpenSearch,
because the query is a vector by then.

### What the model reads

The values of `document_fields`, at most 50 fields, one after the other. A field in an object is `machine.name`. A field that the search
shows in `fields` is taken from there, others from `_source`: a field that `_source` leaves out is empty for the model too. Models
read a few hundred words of a text and leave out the rest.

### How fast is it?

With `ms-marco-TinyBERT-L-2-v2`, the smallest of these models, 20 short hits took 6 ms and 50 took 15 ms, on a server with four cores. The time
grows with the number of hits, the length of the texts and the size of the model.

## Rank by a number

`by_field` sorts by a number in the documents and needs no model:

```json
{ "response_processors": [ { "rerank": { "by_field": {
  "target_field": "reviews.stars", "keep_previous_score": true
} } } ] }
```

| Option | What it does |
|---|---|
| `target_field` | The number that becomes the score. A hit without one fails the search |
| `remove_target_field` | `true` leaves the field out of the answer. Default: `false` |
| `keep_previous_score` | `true` writes the score that the hit had into `previous_score`. Default: `false` |
| `previous_score_field` | Another name for `previous_score` |

This sorts the hits of the answer, not all documents. For those, use `sort`.

## Who may do what

Who searches needs `cluster:admin/opensearch/ml/predict` on the cluster. The model reads only what the caller may see.

## Limits

- When the model fails, the search fails. `"ignore_failure": true` in the processor shows the hits as they were found instead.
- A scroll ranks its first page only.
