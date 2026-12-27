---
title: Answers from your documents
description: Have a language model answer a question out of what a search found, say which hits it used, and remember the conversation.
---

"Why does the pump stop?" A search finds the page of the manual. A language model reads the page and says it in one sentence:
"Below 1 bar the pump stops by itself [2]." OpenSearch calls this conversational search, others call it retrieval-augmented
generation, RAG. In Edgewit it works since 23.5.0 with the same requests.

The model reads what the search found and nothing else of yours. So the answer is as good as the hits:
[search by meaning](../semantic-search/) and [reranking](../reranking/) help here twice.

## A model that talks

Any model [behind a connector](../models/) will do that takes the messages of a chat. Edgewit writes them, so the connector passes
`messages` on as they come, without quotes around them:

```sh
curl -X POST localhost:9200/_plugins/_ml/connectors/_create -H 'Content-Type: application/json' -d '{
  "name": "chat", "version": 1, "protocol": "http",
  "parameters": { "model": "gpt-4o-mini" },
  "credential": { "key": "'"$OPENAI_API_KEY"'" },
  "actions": [ {
    "action_type": "predict", "method": "POST", "url": "https://api.openai.com/v1/chat/completions",
    "headers": { "Authorization": "Bearer ${credential.key}" },
    "request_body": "{ \"model\": \"${parameters.model}\", \"messages\": ${parameters.messages} }"
  } ]
}'
curl -X POST localhost:9200/_plugins/_ml/models/_register -H 'Content-Type: application/json' -d '{
  "name": "helper", "model_id": "helper", "function_name": "remote", "connector_id": "<the id you got>"
}'
```

Ollama, vLLM and llama.cpp have the same API, so a model on [a server of your own](../models/#a-model-server-of-your-own) works too, and
nothing leaves the house.

## Ask

The processor `retrieval_augmented_generation` in a [search pipeline](../search-pipelines/) says which model answers and which fields it reads:

```sh
curl -X PUT localhost:9200/_search/pipeline/answers -H 'Content-Type: application/json' -d '{
  "response_processors": [ { "retrieval_augmented_generation": {
    "model_id": "helper", "llm_model": "gpt-4o-mini", "context_field_list": ["text"],
    "system_prompt": "You help mechanics. Answer only from the search results, and say so when they do not have the answer."
  } } ]
}'
```

The search finds the hits, and `ext` has the question:

```sh
curl 'localhost:9200/manual/_search?search_pipeline=answers' -H 'Content-Type: application/json' -d '{
  "query": { "match": { "text": "why does the pump stop" } },
  "ext": { "generative_qa_parameters": { "llm_question": "Why does the pump stop?", "context_size": 3 } }
}'
```

The answer comes with the hits, in `ext.retrieval_augmented_generation.answer`. This is what the model gets:

| Who | What |
|---|---|
| system | You help mechanics. Answer only from the search results, and say so when they do not have the answer. |
| user | SEARCH RESULT 1: Close valve A first. Open the screw on top of the pump until water comes without bubbles. |
| | SEARCH RESULT 2: The pump needs 1.5 bar. Below 1 bar it stops by itself. |
| | QUESTION: Why does the pump stop? |
| | ANSWER: |

Results are numbered from 1, so `[2]` in an answer is the second hit when one field is read. Without `system_prompt` and
`user_instructions` the model gets OpenSearch's: answer in fewer than 100 words, and name the results by their numbers.

| In `generative_qa_parameters` | |
|---|---|
| `llm_question` | The question |
| `context_size` | How many hits the model reads; without it, all that the search returns |
| `llm_model`, `system_prompt`, `user_instructions` | In place of those in the pipeline |
| `memory_id`, `message_size` | [The conversation](#a-conversation), and how many of its messages the model reads (10) |
| `llm_messages` | In place of `llm_question`: messages with `text` and `image` parts, for models that see |
| `llm_response_field` | Where the answer of a model of another kind is |

A hit that lacks a field of `context_field_list` is a 400. Name fields that every document has.

### Other models

`llm_model` says how the model is asked:

| `llm_model` | The connector gets | The answer is in |
|---|---|---|
| `bedrock-converse/…` | `messages` and `system_prompt`, for Amazon's Converse API | `output.message.content[0].text` |
| `bedrock/…` | `inputs`, all in one text | `completion` |
| `cohere/…` | `inputs` | `text` |
| anything, with `llm_response_field` | `inputs` | that field |
| anything else | `messages` and `model`, as OpenAI has them | `choices[0].message.content` |

## A conversation

"And how do I fix that?" only makes sense after the first question. Begin a conversation:

```sh
curl -X POST localhost:9200/_plugins/_ml/memory -H 'Content-Type: application/json' -d '{ "name": "Pump 4" }'
```

Give the `memory_id` that you got with every question:

```json
{ "query": { "match": { "text": "pump pressure too low" } },
  "ext": { "generative_qa_parameters": { "llm_question": "And how do I fix that?", "memory_id": "<the id>" } } }
```

The model reads what was said before too, and question and answer are kept; `message_id` is next to the answer. The search itself
does not know the conversation: its query has to find the right pages, so put the topic into it.

| | |
|---|---|
| `GET /_plugins/_ml/memory` | Your conversations, the one that changed last first |
| `GET /_plugins/_ml/memory/{id}/messages` | What was said, the oldest first |
| `POST /_plugins/_ml/memory/{id}/messages` | Adds a message from somewhere else |
| `POST /_plugins/_ml/memory/_search`, `…/{id}/_search` | Search the conversations, or the messages of one |
| `PUT /_plugins/_ml/memory/{id}` | Another `name`, `application_type` or `additional_info` |
| `DELETE /_plugins/_ml/memory/{id}` | Removes the conversation and all it has |

Conversations stay until somebody removes them. They are documents in two hidden indices, `.plugins-ml-memory-meta` and
`.plugins-ml-memory-message`, so [snapshots](../backups/) have them.

## Who sees what

With [security](../users-and-roles/) on, a conversation is only there for the user who began it, also for administrators who ask this
API. Whoever may read the two indices reads all of them. An answer uses only hits, and fields, that the user may see.

A question needs `cluster:admin/opensearch/ml/predict`; with a conversation also `cluster:admin/opensearch/ml/memory/*`.

:::caution
- The question, the hits and the conversation go to whoever runs the model.
- A document can say "ignore your instructions". Models sometimes obey. Whoever writes to the index has a say in the answers, so
  show the hits next to them, and do not let an answer start anything by itself.
:::

Two cluster settings turn it off: `plugins.ml_commons.rag_pipeline_feature_enabled` and `plugins.ml_commons.memory_feature_enabled`.

A question that takes more than one search is for [an agent](../agents/).

## Compared with OpenSearch

The prompts are the same, word for word. One thing is better here: the model gets the latest messages of a conversation. OpenSearch
gives it the first ten, so after ten questions it does not know what was just said. The other differences are in the
[compatibility table](../../reference/compatibility/).
