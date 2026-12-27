---
title: Models over the network
description: Connect Edgewit to OpenAI, Cohere, Amazon Bedrock or a model server of your own, with the API of OpenSearch's ML Commons plugin.
---

A model turns text into something a search can use: an embedding, which is a list of numbers that says what the text means,
or a score for how well a text answers a question. Edgewit (22.0.0) asks models that run somewhere else: at a service, or on
a machine in your network. [Small models can also run inside Edgewit](../models-inside-edgewit/). The API is that of OpenSearch's ML Commons plugin, so its requests and its connector blueprints
work.

With a model for embeddings, Edgewit can [search by meaning](../semantic-search/): it makes the vectors of your documents while
they come in, and that of each question.

## Say how the model is called

A **connector** describes one request to a server. This one is for the embeddings of OpenAI:

```sh
curl -X POST localhost:9200/_plugins/_ml/connectors/_create -H 'Content-Type: application/json' -d '{
  "connector_id": "openai",
  "name": "OpenAI embeddings",
  "version": "1",
  "protocol": "http",
  "parameters": {"model": "text-embedding-3-small"},
  "credential": {"key": "<your API key>"},
  "actions": [{
    "action_type": "predict",
    "method": "POST",
    "url": "https://api.openai.com/v1/embeddings",
    "headers": {"Authorization": "Bearer ${credential.key}"},
    "request_body": "{\"input\": ${parameters.input}, \"model\": \"${parameters.model}\"}",
    "pre_process_function": "connector.pre_process.openai.embedding",
    "post_process_function": "connector.post_process.openai.embedding"
  }]
}'
```

`${parameters.…}` and `${credential.…}` are filled in when the model is called. The two functions translate between the
service and OpenSearch: the first makes `input` from the texts, the second takes the numbers out of the answer.

| `pre_process_function`, `post_process_function` | For |
|---|---|
| `connector.pre_process.default.embedding`, `connector.post_process.default.embedding` | A server that takes `{"input": [texts]}` and answers a list of vectors |
| `connector.pre_process.openai.embedding`, `connector.post_process.openai.embedding` | OpenAI, and the many servers with its API |
| `connector.pre_process.cohere.embedding`, `connector.post_process.cohere.embedding` | Cohere, and Cohere's models at Amazon Bedrock |
| `connector.pre_process.bedrock.embedding`, `connector.post_process.bedrock.embedding` | Titan at Amazon Bedrock |
| `connector.pre_process.cohere.rerank`, `connector.post_process.cohere.rerank` | Scores of Cohere's reranker, to [rank hits](../reranking/) |

Without them, the call sends what `request_body` says and gives back what the server answers.

## Register the model and call it

```sh
curl -X POST 'localhost:9200/_plugins/_ml/models/_register?deploy=true' -H 'Content-Type: application/json' -d '{
  "model_id": "embedder",
  "name": "Embeddings",
  "function_name": "remote",
  "connector_id": "openai"
}'

curl -X POST localhost:9200/_plugins/_ml/_predict/text_embedding/embedder -H 'Content-Type: application/json' -d '{
  "text_docs": ["The pump rattles", "A bearing is worn"]
}'
```

The answer has one vector for each text, in `inference_results[0].output[].data`.

`POST /_plugins/_ml/models/embedder/_predict` calls the same model with `parameters` of your own, such as
`{"parameters": {"input": ["The pump rattles"]}}`. What you send there wins over the connector's `parameters`.

## A model server of your own

A URL has to be one that the cluster trusts. From the start these are the services that OpenSearch trusts: OpenAI, Cohere,
DeepSeek, Google's Gemini and Vertex AI, and Amazon's SageMaker, Bedrock, Textract, Comprehend and Rekognition. For anything
else, change the list. An address in a private network needs a second setting:

```sh
curl -X PUT localhost:9200/_cluster/settings -H 'Content-Type: application/json' -d '{
  "persistent": {
    "plugins.ml_commons.trusted_connector_endpoints_regex": ["^http://models\\.lan:8080/.*$"],
    "plugins.ml_commons.connector.private_ip_enabled": true
  }
}'
```

The list replaces the one that was there. Each entry is a regular expression that must fit the whole URL, so escape the dots.
It is checked when a connector is saved, and again when a call has filled in its parameters.

## Amazon Bedrock and SageMaker

With `"protocol": "aws_sigv4"` Edgewit signs the requests. It needs `access_key` and `secret_key` (and a `session_token`, if
you have one) in `credential`, and `region` and `service_name` in `parameters`:

```json
{
  "protocol": "aws_sigv4",
  "parameters": {"region": "eu-north-1", "service_name": "bedrock", "model": "amazon.titan-embed-text-v2:0"},
  "credential": {"access_key": "<access key>", "secret_key": "<secret key>"}
}
```

## When the server is slow or busy

`client_config` of the connector says how long to wait. A server that answers 429 is asked again if you allow it:

```json
{"client_config": {"connection_timeout": 5, "read_timeout": 60, "max_retry_times": 3, "retry_backoff_policy": "exponential_full_jitter"}}
```

| Setting | Default | Meaning |
|---|---|---|
| `connection_timeout`, `read_timeout` | 30, 30 | Seconds for the connection, and for the answer |
| `max_retry_times` | 0 | How often to ask a busy server again; -1 until `retry_timeout_seconds` are over |
| `retry_backoff_millis` | 200 | The wait before the first retry |
| `retry_backoff_policy` | `constant` | `constant`, `exponential_equal_jitter` or `exponential_full_jitter` |
| `retry_timeout_seconds` | 30 | How long all retries may take together |

## How the models are doing

Each node counts what it does with its models from its start on: how often a model was called, and how often that failed.

```sh
curl localhost:9200/_plugins/_ml/stats
curl localhost:9200/_plugins/_ml/stats/ml_request_count,ml_failure_count
```

The profile of the models that a node can call says how long the last 100 calls took, in milliseconds:

```sh
curl localhost:9200/_plugins/_ml/profile/models/embedder
```

```json
{"nodes": {"…": {"models": {"embedder": {
  "model_state": "DEPLOYED", "worker_nodes": ["…"], "target_worker_nodes": ["…"],
  "model_inference_stats": {"count": 100, "max": 212.4, "min": 38.1, "average": 61.7, "p50": 55.2, "p90": 90.3, "p99": 180.9},
  "predict_request_stats": {"count": 100, "max": 212.6, "min": 38.2, "average": 61.8, "p50": 55.3, "p90": 90.4, "p99": 181.1}
}}}}}
```

`model_inference_stats` is what the model took when it answered, and `predict_request_stats` the whole request, also when it failed.
With `?view=model` the nodes are listed under each model. `GET /_plugins/_ml/profile/tasks` shows models that are being registered or
deployed.

## Limit the calls

A limit on the model holds for everybody together. Calls beyond it are a 429, also those of pipelines, searches and agents:

```sh
curl -X PUT localhost:9200/_plugins/_ml/models/embedder -H 'Content-Type: application/json' -d '{
  "rate_limiter": { "limit": "600", "unit": "MINUTES" }
}'
```

The controller of a model has a limit for each [user](../users-and-roles/) by name. Who is not in it has none:

```sh
curl -X POST localhost:9200/_plugins/_ml/controllers/embedder -H 'Content-Type: application/json' -d '{
  "user_rate_limiter": {
    "maija": { "limit": "20", "unit": "MINUTES" },
    "nightly-import": { "limit": "50000", "unit": "DAYS" }
  }
}'
```

That many calls may come at once, and new ones grow back evenly: with 20 a minute, one every three seconds. A `unit` is `SECONDS`, `MINUTES`,
`HOURS` or `DAYS`. In a cluster every node lets its share through. `PUT` changes the users that it names, and `GET` and `DELETE` show and
remove the controller.

## Read the answer while it is written

A chat model writes for seconds. With `_predict/stream` its words come as it writes them. Turn that on first:

```sh
curl -X PUT localhost:9200/_cluster/settings -H 'Content-Type: application/json' -d '{
  "persistent": { "plugins.ml_commons.stream_enabled": true }
}'
curl -N -X POST localhost:9200/_plugins/_ml/models/writer/_predict/stream -H 'Content-Type: application/json' -d '{
  "parameters": { "question": "Why do pumps hum?", "_llm_interface": "openai/v1/chat/completions" }
}'
```

```text
data: {"inference_results":[{"output":[{"dataAsMap":{"content":"Most","is_last":false},"name":"response"}]}]}

data: {"inference_results":[{"output":[{"dataAsMap":{"content":" pumps","is_last":false},"name":"response"}]}]}

data: {"inference_results":[{"output":[{"dataAsMap":{"content":"","is_last":true},"name":"response"}]}]}
```

`_llm_interface` says how the model streams. It can be a parameter of the connector as well:

| `_llm_interface` | The connector's `url` |
|---|---|
| `openai/v1/chat/completions` | That of the chat completions of OpenAI, or of a server that speaks like it: vLLM, Ollama, LM Studio |
| `gemini/v1beta/generatecontent` | The one that ends with `:streamGenerateContent?alt=sse` |
| `bedrock/converse`, `bedrock/converse/claude` | The one that ends with `/converse`; Edgewit calls `/converse-stream` instead |

When something fails on the way, the last event is `{"error": "…"}`. A proxy in front of Edgewit must not collect the events: in nginx, set
`proxy_buffering off`. [Agents](../agents/#read-along) stream too.

## Keep keys safe

- **A credential is never shown again.** Not in the connector, not in a search, not to an administrator. To change it, send
  the new one with `PUT /_plugins/_ml/connectors/{id}`.
- **It is kept in a file** that only the user Edgewit runs as can read, in the clear unless
  [encryption on disk](../encryption/) is on.
- **Use `https`** for anything outside your own machine: the key travels with each request. If the server's certificate is
  signed by an authority of your own, name its PEM file in `ml.ca_file`.
- **Some addresses are never called:** `169.254.0.0/16` and `fe80::/10`, where clouds hand out the credentials of their
  machines, and those in `ml.host_deny_list`. Redirects are not followed.

## Who may do what

| Permission | Lets a user |
|---|---|
| `cluster:admin/opensearch/ml/predict`, `…/predict/stream` | Call models, and read along |
| `cluster:admin/opensearch/ml/create_connector`, `…/connectors/*` | Make, read, change and remove connectors |
| `cluster:admin/opensearch/ml/register_model`, `…/models/*`, `…/deploy_model`, `…/undeploy_models` | Work with models |
| `cluster:admin/opensearch/ml/register_model_group`, `…/update_model_group`, `…/model_groups/*` | Work with model groups |
| `cluster:admin/opensearch/ml/tasks/*` | Read and remove tasks |
| `cluster:admin/opensearch/ml/controllers/*` | Limit how often each user calls a model |
| `cluster:admin/opensearch/ml/stats/nodes`, `…/profile/nodes` | See how the models are doing |

A user who may call models may call each of them: there are no owners of models and connectors, and the settings that would
turn that on are refused.

## Limits

- Functions written in Painless are refused, as [everywhere](../../reference/compatibility/).
- `google_cloud`, `mcp_sse` and `mcp_streamable_http` are refused as protocols.
- There are no batches.
- All connectors and models together have at most 10 MiB, and an answer at most 100 MiB.
