---
title: Words that a model finds
description: Find texts that use other words for the same thing, without vectors. A model gives each text the words that stand for it, and the neural_sparse query adds up what they weigh.
---

"The pump is leaking" and "water on the floor below the motor" are about the same thing. A search by words does not see it. A
[search by vectors](../semantic-search/) does, but it cannot say why.

A *sparse encoder* takes the middle way. It is a model that gives a text the words that stand for it: those that are in it, and
others that could be. Each has a weight:

```json
{ "leaking": 2.1, "pump": 1.9, "leak": 1.6, "water": 0.8, "broken": 0.4 }
```

A question gets words too. A document scores the sum over the words that both have, weight times weight. In Edgewit (22.9.0) that is
the query `neural_sparse`, as in OpenSearch.

## Find the words while documents come in

You need a model: [one that Edgewit runs](#a-model-inside-edgewit), or [one that it calls](#a-model-behind-a-connector). Here its id is
`sparse`. The processor `sparse_encoding` puts the words that it finds in one field into another, of the type `rank_features`:

```sh
curl -X PUT localhost:9200/_ingest/pipeline/words -H 'Content-Type: application/json' -d '{
  "processors": [
    { "sparse_encoding": { "model_id": "sparse", "field_map": { "note": "note_words" }, "batch_size": 32,
                           "prune_type": "max_ratio", "prune_ratio": 0.1 } }
  ]
}'
curl -X PUT localhost:9200/notes -H 'Content-Type: application/json' -d '{
  "settings": { "index.default_pipeline": "words" },
  "mappings": { "properties": {
    "note": { "type": "text" },
    "note_words": { "type": "rank_features" }
  } }
}'
```

`model_id`, `field_map`, `batch_size` and `skip_existing` are those of [`text_embedding`](../semantic-search/#make-vectors-while-documents-come-in).
A model finds a hundred words or more in a long text, and most say little. Leave them out, and the index is smaller and faster:

| `prune_type` | Keeps | `prune_ratio` |
|---|---|---|
| `max_ratio` | words that weigh at least this share of the heaviest | 0 to 1; 0.1 is a good start |
| `top_k` | so many words | a whole number |
| `abs_value` | words that weigh at least this | 0 or more |
| `alpha_mass` | the heaviest words, up to this share of the sum | 0 to 1 |
| `none` (default) | all | |

## Ask

```sh
curl localhost:9200/notes/_search -H 'Content-Type: application/json' -d '{
  "_source": ["note"],
  "query": { "neural_sparse": { "note_words": { "query_text": "is the pump leaking?" } } }
}'
```

This query names no model. Edgewit then cuts the question into the pieces of words that BERT knows, and gives each the weight that
OpenSearch ships: rare words count more. That takes no time, and it is how the models with `doc` in their name are meant to be used:
the model works once for each document, and never for a search.

| Where the words of a question come from | |
|---|---|
| nothing else is given | the analyzer `bert-uncased`, which is part of Edgewit |
| `"analyzer": "mbert-uncased"` | the pieces of words in a hundred languages, with their weights (38.1.0). For models made from multilingual BERT |
| `"analyzer": "…"` | another analyzer. Each word weighs 1, unless the analyzer says something else |
| `"model_id": "…"` | a model. Models without `doc` in their name find other words for the question too, and need this |
| `"query_tokens": {"pump": 2.5, "leak": 1}` | your application. Weights are above 0 and at most 64 |

`boost` multiplies the score. A [search pipeline](../semantic-search/#leave-the-model-out-of-the-query) with
`neural_query_enricher` names the model for these queries too.

**The words of the question and of the documents have to be from the same vocabulary.** All of OpenSearch's sparse models have
BERT's, in small letters.

### Numbers instead of words

A field of the type `sparse_vector` (38.1.0) keeps the numbers that the model knows its words by, as OpenSearch's own sparse vectors do:

```sh
curl -X PUT localhost:9200/notes-by-number -H 'Content-Type: application/json' -d '{
  "mappings": { "properties": {
    "note_words": { "type": "sparse_vector", "method": { "name": "seismic", "parameters": { "n_postings": 300 } } }
  } }
}'
curl -X PUT 'localhost:9200/notes-by-number/_doc/1?refresh=true' -H 'Content-Type: application/json' -d '{
  "note_words": { "10216": 1.9, "24325": 2.1 }
}'
curl localhost:9200/notes-by-number/_search -H 'Content-Type: application/json' -d '{
  "query": { "neural_sparse": { "note_words": { "query_text": "is the pump leaking?" } } }
}'
```

You change nothing else: `sparse_encoding` and `neural_sparse` see the type of the field and ask for numbers. `method` is needed, and
its parameters are checked and kept. They tune OpenSearch's approximate search; Edgewit finds all of the best documents without them.
The query takes a filter in the place where OpenSearch has it:

```json
{ "neural_sparse": { "note_words": {
  "query_tokens": { "10216": 2 },
  "method_parameters": { "filter": { "term": { "site": "north" } } }
} } }
```

As in OpenSearch, a document that passes this filter without any of the words is found too, with a score of 0. Put the query and the
filter into a `bool` to leave those out.

Take `rank_features` when you want to read the words in `_source`, and `sparse_vector` when a mapping or a client comes from OpenSearch.

### See why

`"explain": true` lists the words that matched, with both weights. And the field is in `_source` like any other, so you can read
what the model made of a text.

## Together with other searches

It is a query like any other: put it into a `bool` with filters, into `nested`, or into a
[`hybrid`](../vector-search/#words-and-meaning-in-one-search) beside a `match`. [A ranking model](../reranking/) can put the first hits in
order afterwards.

### Two phases

A long question with many light words makes each search read many documents. The processor `neural_sparse_two_phase_processor` finds
documents by the heavy words, and scores only the best of them by all words:

```sh
curl -X PUT localhost:9200/_search/pipeline/two-phases -H 'Content-Type: application/json' -d '{
  "request_processors": [ { "neural_sparse_two_phase_processor": {
    "two_phase_parameter": { "prune_ratio": 0.4, "expansion_rate": 5 }
  } } ]
}'
```

| Option | What it does |
|---|---|
| `prune_ratio`, `prune_type` | Which words are heavy, as in the table above. Default: `max_ratio` with 0.4 |
| `expansion_rate` | How many times `size` documents are scored by all words. Default: 5 |
| `max_window_size` | The search fails when that would be more. Default: 10,000 |

A document that has only light words of the question is not found then.

## A model inside Edgewit

Take one from OpenSearch's
[list of sparse models](https://docs.opensearch.org/latest/ml-commons-plugin/pretrained-models/#sparse-encoding-models), once
[models have memory](../models-inside-edgewit/#give-models-memory):

```sh
curl -X POST 'localhost:9200/_plugins/_ml/models/_register?deploy=true' -H 'Content-Type: application/json' -d '{
  "model_id": "sparse",
  "name": "amazon/neural-sparse/opensearch-neural-sparse-encoding-doc-v2-mini",
  "function_name": "SPARSE_ENCODING",
  "version": "1.0.0",
  "model_format": "TORCH_SCRIPT"
}'
```

Models built like BERT, DistilBERT, RoBERTa and MPNet work. `…-doc-v3-gte` is of another kind and is refused.

`SPARSE_TOKENIZE` registers a tokenizer with a table of weights, for questions: `tokenizer.json`, and `idf.json` with an object such as
`{"pump": 5.1}`. A word that is not in the table weighs 1.

Try either with a text:

```sh
curl -X POST localhost:9200/_plugins/_ml/_predict/sparse_encoding/sparse -H 'Content-Type: application/json' -d '{
  "text_docs": ["The pump is leaking"]
}'
```

## A model behind a connector

A [connector](../models/) to a model server works when the answer is a list with an object of words for each text:

```json
[ { "leaking": 2.1, "pump": 1.9 }, { "alarm": 2.4 } ]
```

or `{"response": [ … ]}` around it. Such a connector needs no `post_process_function`.

## Who may do what

A write or a search that asks a model needs `cluster:admin/opensearch/ml/predict` on the cluster. One that finds the words by an analyzer
or brings them needs nothing more than the permissions for the index.

## Limits

- `neural_sparse` reads every document that has one of the words, in both types of fields. OpenSearch searches the `sparse_vector`
  fields of very large segments approximately.
- The index keeps a weight to 0.4 %, as OpenSearch's does.
- `neural_sparse` with a model does not work in the filter of an alias, in a [saved search](../saved-searches/) or in `filter_query`.
