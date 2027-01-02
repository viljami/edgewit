---
title: Set up in one go
description: Keep a connector, a model, a pipeline and an index as one template. Edgewit sets them up in order, and takes them away again.
---

A [search by meaning](../semantic-search/) takes five requests: a model, its deployment, an ingest pipeline that names the model, and an
index that names the pipeline. Each needs an id that the one before has just answered. That is fine once. On the tenth machine you want
to send one file.

That file is a template of [Flow Framework](https://docs.opensearch.org/latest/automating-configurations/index/), as OpenSearch has it.
Edgewit takes the same templates since 25.12.0.

## Start from a ready one

Edgewit brings 16 templates. This one sets up a search by meaning with [a model inside Edgewit](../models-inside-edgewit/),
which needs `ml.model_memory_mb` in the configuration:

```sh
curl -X POST 'localhost:9200/_plugins/_flow_framework/workflow?use_case=semantic_search_with_local_model&provision=true' \
  -H 'Content-Type: application/json' -d '{
  "create_index.name": "manuals",
  "text_embedding.field_map.input": "text"
}'
```

```json
{ "workflow_id": "8xL-J5EB2WnQ0V7k3Y1a" }
```

The body has what should be different from the defaults. Everything else has one, but for keys and models that only you know: when
one is missing, the answer names it. Ask how far it is:

```sh
curl localhost:9200/_plugins/_flow_framework/workflow/<workflow_id>/_status
```

`state` is `PROVISIONING`, then `COMPLETED`, or `FAILED` with the reason in `error`. `resources_created` lists what was made, with the ids.

| `use_case` | What it sets up | What you have to give |
|---|---|---|
| `semantic_search`, `semantic_search_with_query_enricher` | An ingest pipeline and an index for a model that you have; the second also a search pipeline, so that searches need not name the model | `create_ingest_pipeline.model_id` |
| `hybrid_search` | The same, and a search pipeline that brings words and meaning [together](../semantic-search/) | `create_ingest_pipeline.model_id` |
| `semantic_search_with_local_model`, `hybrid_search_with_local_model`, `local_neural_sparse_search_bi_encoder` | The same with a model inside Edgewit, which it fetches; the last one [with words that a model finds](../sparse-search/) | |
| `semantic_search_with_cohere_embedding`, `semantic_search_with_cohere_embedding_query_enricher` | The same with a model of Cohere | `create_connector.credential.key` |
| `semantic_search_with_reindex` | The same, and it copies the documents of an index into the new one | `create_connector.credential.key`, `reindex.source_index` |
| `multimodal_search` | An ingest pipeline and an index for [texts and pictures](../semantic-search/#pictures), for a model that you have (38.1.0) | `create_ingest_pipeline.model_id` |
| `multimodal_search_with_bedrock_titan` | The same with Amazon Titan, in AWS (38.1.0) | `create_connector.credential.access_key`, `.secret_key`, `.session_token` |
| `conversational_search_with_llm_deploy` | A chat model of Cohere and a search pipeline that [answers from your documents](../answers-from-documents/) | `create_connector.credential.key` |
| `open_ai_embedding_model_deploy`, `openai_chat_model_deploy`, `cohere_embedding_model_deploy`, `cohere_chat_model_deploy` | Only a connector and a model | `create_connector.credential.key` |
| `bedrock_titan_embedding_model_deploy`, `bedrock_titan_multimodal_model_deploy` | Only a connector and a model, in AWS | `create_connector.credential.access_key`, `.secret_key`, `.session_token` |

Leave out `provision=true` to look first: `GET …/workflow/<workflow_id>` shows the whole template with its parameters, which are the
names you can change.

## Write your own

A template has nodes. Each is one step, and can take what another one brought:

```json title="workshop.json"
{
  "name": "Workshop search",
  "workflows": {
    "provision": {
      "nodes": [
        {
          "id": "connect",
          "type": "create_connector",
          "user_inputs": {
            "name": "embedder", "description": "The model in the cellar", "version": "1", "protocol": "http",
            "parameters": { "model": "bge-m3" },
            "credential": { "key": "${{ key }}" },
            "actions": [ {
              "action_type": "predict", "method": "POST", "url": "http://cellar:11434/v1/embeddings",
              "headers": { "Authorization": "Bearer ${credential.key}" },
              "request_body": "{ \"input\": ${parameters.input}, \"model\": \"${parameters.model}\" }",
              "pre_process_function": "connector.pre_process.openai.embedding",
              "post_process_function": "connector.post_process.openai.embedding"
            } ]
          }
        },
        {
          "id": "model",
          "type": "register_remote_model",
          "previous_node_inputs": { "connect": "connector_id" },
          "user_inputs": { "name": "embedder", "deploy": true }
        },
        {
          "id": "embed",
          "type": "create_ingest_pipeline",
          "previous_node_inputs": { "model": "model_id" },
          "user_inputs": {
            "pipeline_id": "embed-text",
            "configurations": {
              "processors": [ { "text_embedding": { "model_id": "${{ model.model_id }}", "field_map": { "text": "meaning" } } } ]
            }
          }
        },
        {
          "id": "index",
          "type": "create_index",
          "previous_node_inputs": { "embed": "pipeline_id" },
          "user_inputs": {
            "index_name": "manuals",
            "configurations": {
              "settings": { "index.knn": true, "default_pipeline": "${{ embed.pipeline_id }}" },
              "mappings": { "properties": {
                "text": { "type": "text" },
                "meaning": { "type": "knn_vector", "dimension": 1024 }
              } }
            }
          }
        }
      ]
    }
  }
}
```

- `previous_node_inputs` says which output a step takes from which node. A step also begins after all that it takes something from.
  `edges` put others in order: `"edges": [ { "source": "embed", "dest": "index" } ]`.
- `${{ node.output }}` is what a node before it brought, in any text. `${{ name }}` is a parameter of the request.
- `configurations` is the body that the API would take.

Keep the template first. It is checked, and a circle or a missing input is refused. Then carry it out, and wait for it:

```sh
curl -X POST localhost:9200/_plugins/_flow_framework/workflow \
  -H 'Content-Type: application/json' --data-binary @workshop.json
curl -X POST 'localhost:9200/_plugins/_flow_framework/workflow/<workflow_id>/_provision?wait_for_completion_timeout=60s' \
  -H 'Content-Type: application/json' -d '{ "key": "'"$MODEL_KEY"'" }'
```

The key is in the request and not in the file, so the file can go into git. Edgewit keeps the connector's key as with
[any connector](../models/), and shows it to nobody.

### The steps

`GET /_plugins/_flow_framework/workflow/_steps` lists all steps with what they need and bring.

| For | Steps |
|---|---|
| Models | `create_connector`, `register_model_group`, `register_remote_model`, `register_local_pretrained_model`, `register_local_sparse_encoding_model`, `register_local_custom_model`, `deploy_model`, `undeploy_model` |
| Agents | `create_tool`, `register_agent` |
| Indices and pipelines | `create_index`, `update_index`, `reindex`, `create_ingest_pipeline`, `update_ingest_pipeline`, `create_search_pipeline`, `update_search_pipeline` |
| Taking things away | `delete_connector`, `delete_model`, `delete_agent` |
| A pause | `noop` with a `delay` |

A step has 10 seconds, one that registers a model inside Edgewit a minute. `"node_timeout": "5m"` in its `user_inputs` gives it longer, for a
large model on a slow line.

## Change it later

Send the whole template again with `reprovision=true`. Edgewit makes the nodes that are new, and changes the pipelines and the settings of
indices that are different. The rest stays as it is:

```sh
curl -X PUT 'localhost:9200/_plugins/_flow_framework/workflow/<workflow_id>?reprovision=true' \
  -H 'Content-Type: application/json' --data-binary @workshop.json
```

Connectors, models and agents cannot change like this, and no node can go: then the request is refused, and nothing happens.

## Take it away

```sh
curl -X POST 'localhost:9200/_plugins/_flow_framework/workflow/<workflow_id>/_deprovision?allow_delete=manuals,embed-text'
```

This removes what the workflow made, the last thing first. Indices and pipelines stay unless `allow_delete` names them, because
documents do not come back. Groups of models always stay. The template is still there and can be carried out again, until you `DELETE` it.

## Who may do what

Every step is a request with the rights of the user who asked for the workflow. Somebody who may not create the index `manuals` cannot do
it with a template either: the step fails with the same reason. The requests themselves need the permissions
`cluster:admin/opensearch/flow_framework/*`.

## Good to know

- Steps run one after another, on the cluster manager. When one fails, the rest does not begin, and what was made stays until you
  deprovision it.
- When the cluster manager stops in the middle, the workflow is `FAILED`. Deprovision it and begin again.
- `plugins.flow_framework.enabled` turns all of it off. `plugins.flow_framework.max_workflows` (1000) and `max_workflow_steps` (50) are the limits.
- Three templates of OpenSearch are not there: two for images and text together, and one for a model that AWS has retired. Those for [agentic search](../agentic-search/) are there since 37.4.0.
