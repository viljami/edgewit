---
title: Models inside Edgewit
description: Run small models in Edgewit itself, for search by meaning and better rankings on a machine without a network, a model server or a GPU.
---

[Search by meaning](../semantic-search/) needs a model that turns texts into vectors. Edgewit (22.7.0) can run one itself, on the
processor of the machine. No text leaves the machine, and nothing else has to be installed. The API and the model files are those
of OpenSearch's ML Commons plugin.

Edgewit comes without a model, and runs none until you give models memory.

## Give models memory

```toml title="edgewit.toml"
[ml]
model_memory_mb = 200
```

Or set `EDGEWIT_ML__MODEL_MEMORY_MB=200`. This is the most that all models on the node may take together. A model that does not fit is
refused with that reason, and everything else goes on.

A model takes about four bytes for each of its numbers. `all-MiniLM-L6-v2`, a good first choice for English, has 23 million and
takes 90 MB.

## Get a model

### One of OpenSearch's

OpenSearch has [a list of pretrained models](https://docs.opensearch.org/latest/ml-commons-plugin/pretrained-models/). Name one of its
sentence transformers, and Edgewit fetches it from OpenSearch's server:

```sh
curl -X POST 'localhost:9200/_plugins/_ml/models/_register?deploy=true' -H 'Content-Type: application/json' -d '{
  "model_id": "embedder",
  "name": "huggingface/sentence-transformers/all-MiniLM-L6-v2",
  "version": "1.0.2",
  "model_format": "ONNX"
}'
```

The answer has a `task_id`, because this takes a while. Ask for the task until its `state` is `COMPLETED`, or `FAILED` with the
reason in `error`:

```sh
curl localhost:9200/_plugins/_ml/tasks/<task_id>
```

With `deploy=true` Edgewit then loads the model. It is ready when `GET /_plugins/_ml/models/embedder` says
`"model_state": "DEPLOYED"`.

### On a machine without internet

Copy the archive to the machine, and say in which directory models may be:

```toml title="edgewit.toml"
[ml]
model_memory_mb = 200
model_path = "/var/lib/models"
```

A model of your own, from a file or an address, has to be allowed first. Then register it with what its vectors are like:

```sh
curl -X PUT localhost:9200/_cluster/settings -H 'Content-Type: application/json' -d '{
  "persistent": {
    "plugins.ml_commons.allow_registering_model_via_url": true,
    "plugins.ml_commons.trusted_url_regex": "^file:///var/lib/models/"
  }
}'

curl -X POST 'localhost:9200/_plugins/_ml/models/_register?deploy=true' -H 'Content-Type: application/json' -d '{
  "model_id": "embedder",
  "name": "all-MiniLM-L6-v2",
  "version": "1",
  "model_format": "ONNX",
  "url": "file:///var/lib/models/all-MiniLM-L6-v2.zip",
  "model_config": {
    "model_type": "bert",
    "embedding_dimension": 384,
    "framework_type": "sentence_transformers",
    "pooling_mode": "mean",
    "normalize_result": true
  }
}'
```

The archive has two files: the model, `.onnx` or TorchScript's `.pt`, and its `tokenizer.json`. OpenSearch's archives are such, and
`optimum-cli export onnx` makes both files from a model of Hugging Face.

Many machines without internet? Put the archives on a server of your own, in the directories that OpenSearch's server has, and
name it in `ml.model_repository`. Then models are registered by name, as above.

### Sent by a client

A client can send the archive itself, in chunks of up to 10 MB, when the cluster allows it. First say what the model is, then send the chunks
as they are:

```sh
curl -X PUT localhost:9200/_cluster/settings -H 'Content-Type: application/json' -d '{
  "persistent": { "plugins.ml_commons.allow_registering_model_via_local_file": true }
}'

split -b 10000000 -d -a 1 all-MiniLM-L6-v2.zip chunk-
curl -X POST localhost:9200/_plugins/_ml/models/_register_meta -H 'Content-Type: application/json' -d '{
  "name": "all-MiniLM-L6-v2",
  "model_id": "embedder",
  "version": "1",
  "function_name": "TEXT_EMBEDDING",
  "model_format": "TORCH_SCRIPT",
  "model_content_hash_value": "<sha256sum of the archive>",
  "total_chunks": 10,
  "model_config": { "model_type": "bert", "embedding_dimension": 384, "framework_type": "sentence_transformers" }
}'

for n in 0 1 2 3 4 5 6 7 8 9; do
  curl -X POST localhost:9200/_plugins/_ml/models/embedder/upload_chunk/$n -H 'Content-Type: application/json' --data-binary @chunk-$n
done
curl -X POST localhost:9200/_plugins/_ml/models/embedder/_deploy
```

The model is `REGISTERING` until the last chunk is there. The chunks stay in a hidden index until the model is removed, so every node of a
cluster can put it together.

## Use it

It is a model like any other. Give its id to `text_embedding` and to `neural`, as [Search by meaning](../semantic-search/) shows, or
ask it for vectors:

```sh
curl -X POST localhost:9200/_plugins/_ml/_predict/text_embedding/embedder -H 'Content-Type: application/json' -d '{
  "text_docs": ["The pump rattles", "A bearing is worn"]
}'
```

The dimension of the `knn_vector` field has to be the model's.

A model with `"function_name": "TEXT_SIMILARITY"` says how well a text answers a question, and
[ranks the hits of a search](../reranking/). One with `SPARSE_ENCODING` finds [words that stand for a text](../sparse-search/).

## What the model needs to be

| | Works | Refused |
|---|---|---|
| Kind | BERT, RoBERTa, DistilBERT, MPNet, ALBERT and models built like them, such as MiniLM; ELECTRA for ranking | All others |
| Tokenizer | WordPiece and Unigram: most models, and those for many languages at once | BPE, such as that of `all-distilroberta-v1` |
| Numbers | 32 bits | Quantized models and those with 16 bits |
| Function | `TEXT_EMBEDDING`, `TEXT_SIMILARITY`, `SPARSE_ENCODING`, `SPARSE_TOKENIZE` | `QUESTION_ANSWERING` |

A model that wants a word before each text gets it, when you put `query_prefix` and `passage_prefix` into `model_config`: documents
get the one, questions the other.

## How fast is it?

With `all-MiniLM-L6-v2` on a server with four cores, a search with a short question took 6 ms, and 1,000 notes of about 20 pieces of words
were embedded in 3.5 seconds. A text of 67 pieces takes 24 ms on one core. Each text uses one core, and as many are computed at once as there
are cores. The model reads what its tokenizer lets through, often 128 to 512 pieces, so
[cut long texts into parts](../semantic-search/#long-texts).

Indexing many documents keeps the processors busy. A search does not wait until all of them are done: it gets its turn after
the few texts that are being computed.

## In a cluster

Register and deploy the model once, on any node. Each node that is asked for vectors fetches its own copy of the files, checks that they
are the same, and loads them when it first needs them. So each of these nodes needs `ml.model_memory_mb`, and has to reach the address. With
`file://`, each needs the file.

## Free the memory

`POST /_plugins/_ml/models/embedder/_undeploy` frees the memory. `DELETE /_plugins/_ml/models/embedder` removes the model and its files.
Other nodes do so within a minute.

## Safety

- Models are read as data. A TorchScript file can carry code; Edgewit reads the numbers in it and runs nothing.
- Users can fetch from an address only when `allow_registering_model_via_url` is on, and only from addresses that fit
  `trusted_url_regex`. Addresses in private networks need `plugins.ml_commons.connector.private_ip_enabled` too, and redirects are checked
  the same way.
- Give `model_content_hash_value`, the SHA-256 of the archive, and Edgewit refuses any other file.
- The permissions are [those of all models](../models/#who-may-do-what).
