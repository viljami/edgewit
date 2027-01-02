---
title: Ask in your own words
description: Agentic search in Edgewit. A search takes a question instead of a query, and a language model writes the query for it, with the rights of the user who asks.
---

A search can take a question. An [agent](../agents/) has a language model write the query, Edgewit runs it, and the answer has hits like any other. This works since 37.4.0, as in OpenSearch.

## Set it up

You need a language model [behind a connector](../models/). Its request has to take `system_prompt` and `user_prompt`, because the tool writes both:

```json
"request_body": "{ \"model\": \"${parameters.model}\", \"messages\": [ { \"role\": \"system\", \"content\": \"${parameters.system_prompt}\" }, { \"role\": \"user\", \"content\": \"${parameters.user_prompt}\" } ] }"
```

Then make an agent with the tool `QueryPlanningTool`. `response_filter` says where the text is in the answer of the model:

```sh
curl -X POST localhost:9200/_plugins/_ml/agents/_register -H 'content-type: application/json' -d '{
  "name": "asks",
  "type": "flow",
  "tools": [ { "type": "QueryPlanningTool", "parameters": {
    "model_id": "<your model>",
    "response_filter": "$.choices[0].message.content"
  } } ]
}'
```

And a [search pipeline](../search-pipelines/) that hands questions to it:

```sh
curl -X PUT localhost:9200/_search/pipeline/ask -H 'content-type: application/json' -d '{
  "request_processors": [ { "agentic_query_translator": { "agent_id": "<the agent_id>" } } ],
  "response_processors": [ { "agentic_context": { "dsl_query": true } } ]
}'
```

With Claude on Amazon Bedrock, [one request](../set-up-in-one-go/) does all of this: `use_case=agentic_search_with_flow_agent`.

## Ask

```sh
curl 'localhost:9200/pumps/_search?search_pipeline=ask' -H 'content-type: application/json' -d '{
  "query": { "agentic": { "query_text": "Which pumps leaked in November?", "query_fields": ["reported", "problem"] } }
}'
```

| In `agentic` | |
|---|---|
| `query_text` | The question, up to 1,000 characters. Required |
| `query_fields` | Fields that the model should look at first, up to 25 |
| `memory_id` | The conversation that this question continues, for an agent with a memory |

The answer shows the query under `ext.dsl_query`. Read it while you try things out: it tells you what the model understood.

The model sees the question, the mappings of the index, and one document with its values cut at 250 characters. When its answer has no JSON in it, the search finds everything, ten documents at a time. `fallback_query` in the
parameters of the tool sets what is asked when the model answers nothing at all.

`agentic` stands alone: next to it, aggregations, a `sort`, a `post_filter` or `collapse` are a 400, because the model writes the whole search. Ask for them in the question.

## Let the agent find the index

An agent of the type `conversational` takes several steps, and can choose the index itself. Give it tools to look around:

```json
{
  "name": "looks", "type": "conversational",
  "llm": { "model_id": "<your model>", "parameters": { "max_iteration": 10 } },
  "memory": { "type": "conversation_index" },
  "parameters": { "_llm_interface": "openai/v1/chat/completions" },
  "tools": [ { "type": "ListIndexTool" }, { "type": "IndexMappingTool" }, { "type": "QueryPlanningTool", "parameters": { "response_filter": "$.choices[0].message.content" } } ]
}
```

Now `POST /_search?search_pipeline=…` works without an index in the URL. `agentic_context` can show with `agent_steps_summary` what the agent did, and always shows the `memory_id`. Send that with the next question, and "only the
ones from Turku" makes sense.

Without a `model_id` of its own, the tool asks the model of the agent. Each step is a call of the model, so an answer that took one call with a flow takes three or more here.

## Give it templates

A model that fills in a good query makes fewer mistakes than one that writes its own. Store the queries you trust as [search templates](../search-templates/), and describe them to the tool:

```json
"parameters": {
  "generation_type": "user_templates",
  "search_templates": "[{\"template_id\": \"by-month\", \"template_description\": \"Reports of one kind of problem in one month\"}]"
}
```

The model chooses one by its description and then writes a query like it.

## Who may do what

The agent searches with the rights of the user who asks. It reads only the mappings and documents that this [user](../users-and-roles/) may see, and an index that it chooses is checked before it is searched. The user needs
`cluster:admin/opensearch/ml/execute`, `…/ml/predict`, and to read the index.

:::caution
The mappings and one document go to whoever runs the model. A question from a stranger is part of the prompt. The worst that it can bring about is another search with the same rights, since the tool only writes queries. An expensive
search is still possible, so set [`search.default_search_timeout`](../configuration/).
:::

## When it fails

The error says how far the search came:

| `reason` begins with | |
|---|---|
| `Agentic search failed - Failed to get agent info` | There is no such agent, or a `flow` got several indices or a `memory_id` |
| `Agentic search failed - Agent execution error` | The model or a tool failed, or what the model wrote is no query |
| `Agentic search blocked` | The search asked for more than the question |
| `failed to create query: Agentic search query must be used as top-level query` | The search ran without the pipeline, or `agentic` is inside another query |

A query that looks something up in another document (`terms` with a lookup, `percolate` by id, `indexed_shape`) is an error here when an agent writes it.
