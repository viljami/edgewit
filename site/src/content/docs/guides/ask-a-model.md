---
title: Ask a model anything
description: Have a model tag documents when they come in, rewrite a search before it runs, or sum up what it found, with the ml_inference processors.
---

Some models make vectors, and [others rank](../reranking/). Others again sort text into classes, translate it, pick names out of it, or answer
in sentences. The processor `ml_inference` (22.10.0) works with all of them, as in OpenSearch. You say which values go to the model, and
where its answer goes.

It runs in three places:

| Where | What for |
|---|---|
| [When a document comes in](#when-documents-come-in) | Tag, translate, sum up |
| [Before a search](#before-a-search) | Correct or rewrite the question, or write the query |
| [After a search](#after-a-search) | Say something about the hits |

For a question that the hits answer there is [a processor of its own](../answers-from-documents/).

## A model to ask

Any model [behind a connector](../models/) will do. This one talks, and gets the text as `text` and what to do with it as `task`. With
`.toString()` a list of texts can stand in the prompt too:

```sh
curl -X POST localhost:9200/_plugins/_ml/connectors/_create -H 'Content-Type: application/json' -d '{
  "name": "chat", "version": 1, "protocol": "http",
  "parameters": { "model": "gpt-4o-mini", "prompt": "${parameters.task} ${parameters.text.toString()}" },
  "credential": { "key": "'"$OPENAI_API_KEY"'" },
  "actions": [ {
    "action_type": "predict", "method": "POST", "url": "https://api.openai.com/v1/chat/completions",
    "headers": { "Authorization": "Bearer ${credential.key}" },
    "request_body": "{ \"model\": \"${parameters.model}\", \"messages\": [ {\"role\": \"user\", \"content\": \"${parameters.prompt}\"} ] }"
  } ]
}'
curl -X POST localhost:9200/_plugins/_ml/models/_register -H 'Content-Type: application/json' -d '{
  "name": "chat", "model_id": "chat", "function_name": "remote", "connector_id": "<the id you got>"
}'
```

## When documents come in

```sh
curl -X PUT localhost:9200/_ingest/pipeline/tagged -H 'Content-Type: application/json' -d '{
  "processors": [ { "ml_inference": {
    "model_id": "chat",
    "model_config": { "task": "Answer with one word: electrical, mechanical or other." },
    "input_map":  [ { "text": "note" } ],
    "output_map": [ { "kind": "choices[0].message.content" } ]
  } } ]
}'
curl -X POST 'localhost:9200/notes/_doc?pipeline=tagged&refresh=true' -H 'Content-Type: application/json' \
  -d '{ "note": "The motor hums, but the shaft does not turn" }'
```

The document is stored with `"kind": "mechanical"`.

- **`input_map`** has the names that the model knows on the left, and paths in the document on the right.
- **`output_map`** has fields of the document on the left, and paths in the model's answer on the right.
- **`model_config`** has values that are always the same.

Text goes to the model as it is, anything else as JSON. Without `output_map` the whole answer goes to `inference_results`, which is a good
way to see what there is.

### Lists

`*` stands for every item. The model gets one list, and must answer with a list of that length to give each item its own:

```json
{ "input_map":  [ { "input": "parts.*.name" } ],
  "output_map": [ { "parts.*.vector": "data[*].embedding" } ] }
```

### Several questions

Each object in `input_map` is one question, and the object at the same place in `output_map` says what becomes of its answer. All are
asked at the same time.

## Before a search

Here a model corrects the question. Paths start at the body of the search:

```sh
curl localhost:9200/notes/_search -H 'Content-Type: application/json' -d '{
  "query": { "match": { "note": "moter hums" } },
  "search_pipeline": { "request_processors": [ { "ml_inference": {
    "model_id": "chat",
    "model_config": { "task": "Correct the spelling. Answer with the corrected text only." },
    "input_map":  [ { "text": "query.match.note.query" } ],
    "output_map": [ { "query.match.note.query": "choices[0].message.content" } ]
  } } ] }
}'
```

The path is `query.match.note.query` for the short form of a query too. Only values that the search has are replaced; paths that begin
with `ext.` are the exception.

To run another search than the one that came, write it as `query_template`. `${name}` is what `output_map` has under that name:

```json
{ "input_map":      [ { "text": "query.match.note.query" } ],
  "output_map":     [ { "better": "choices[0].message.content" } ],
  "query_template": "{ \"query\": { \"neural\": { \"note_vector\": { \"query_text\": \"${better}\", \"model_id\": \"m\" } } } }" }
```

The answer goes in as it is, so a quote in it can break the JSON or change the query. The search still finds only what its caller may
see.

## After a search

Paths start at the `_source` of the hits. Those that begin with `_request.` start at the search:

```sh
curl localhost:9200/notes/_search -H 'Content-Type: application/json' -d '{
  "query": { "match": { "note": "motor" } },
  "search_pipeline": { "response_processors": [ { "ml_inference": {
    "model_id": "chat",
    "model_config": { "task": "Sum up these notes in one sentence." },
    "input_map":  [ { "text": "note" } ],
    "output_map": [ { "ext.ml_inference.summary": "choices[0].message.content" } ]
  } } ] }
}'
```

The model gets the notes of all hits as one list. What it says is in the answer beside the hits:

```json
{ "hits": { "…": "…" }, "ext": { "ml_inference": { "summary": "Two motors hum without turning." } } }
```

- **A name without `ext.ml_inference.`** is a field that each hit gets. When the model answers with a list as long as the hits, each gets
  its own item, else all get the same.
- **`"one_to_one": true`** asks about each hit on its own, at most eight at a time. The model must then take one text, not a list, and a
  page of hits is as many calls.

## Options

| Option | Default | |
|---|---|---|
| `model_id` | | the model |
| `input_map`, `output_map` | | lists of objects, as above |
| `optional_input_map`, `optional_output_map` | | the same for paths that may lead nowhere (searches only) |
| `model_config` | | fixed values |
| `ignore_missing` | `false` | goes on when a path leads nowhere. A search stays as it was, and a hit is left out |
| `ignore_failure` | `false` | goes on when the model fails |
| `override` | `false` | replaces fields that a document or a hit already has |
| `one_to_one` | `false` | asks about each hit on its own (after a search) |
| `query_template` | | the search to run instead (before a search) |
| `max_prediction_tasks` | 10 | the most questions |
| `function_name` | `remote` | what the model is, for one that runs [inside Edgewit](../models-inside-edgewit/), such as `text_embedding` |
| `model_input` | | the request as a template, with `${input_map.text}` and `${model_config.task}`. A model that is not `remote` needs it |
| `full_response_path` | `false` for `remote` | paths begin at the whole answer of `_predict`: `$.inference_results[0].output[0].data` |

A path in `output_map` that ends with `.meanPooling()` or `.maxPooling()` makes one vector of a list of vectors.

## What it costs

A search waits for the model, and so does a write. Edgewit asks the questions of all documents of a `_bulk` at the same time, eight at
once, and equal ones only once. With security on, the caller needs `cluster:admin/opensearch/ml/predict`.
