---
title: Agents
description: Give a language model your searches as tools. It looks at the indices, searches as often as it needs to, and answers.
---

"Which pump broke most often this year, and what does its manual say about that?" No single search answers this. Somebody has to look at
the repairs, count, and then open the right manual. An agent does it: a language model that has your searches as tools, and uses one after
another until it can answer. Agents work since 23.5.0 with the same requests as in OpenSearch.

## A model that calls tools

The model runs [behind a connector](../models/) and has to know tools, as the models of OpenAI, Anthropic and Google do, and many that
Ollama, vLLM and llama.cpp run. An agent fills in four places of the request, so the connector needs them all:

```sh
curl -X POST localhost:9200/_plugins/_ml/connectors/_create -H 'Content-Type: application/json' -d '{
  "name": "chat", "version": 1, "protocol": "http",
  "parameters": { "model": "gpt-4o-mini" },
  "credential": { "key": "'"$OPENAI_API_KEY"'" },
  "actions": [ {
    "action_type": "predict", "method": "POST", "url": "https://api.openai.com/v1/chat/completions",
    "headers": { "Authorization": "Bearer ${credential.key}" },
    "request_body": "{ \"model\": \"${parameters.model}\", \"messages\": [ { \"role\": \"system\", \"content\": \"${parameters.system_prompt}\" }, ${parameters._chat_history:-} { \"role\": \"user\", \"content\": \"${parameters.question}\" } ${parameters._interactions:-} ] ${parameters.tool_configs:-} }"
  } ]
}'
curl -X POST localhost:9200/_plugins/_ml/models/_register -H 'Content-Type: application/json' -d '{
  "name": "thinker", "model_id": "thinker", "function_name": "remote", "connector_id": "<the id you got>"
}'
```

| Place | What the agent puts there |
|---|---|
| `question` | What was asked |
| `_chat_history` | What was said before, in a conversation |
| `_interactions` | The tools that the model called for this question, and what they found |
| `tool_configs` | The tools that it can call |

## Make an agent

```sh
curl -X POST localhost:9200/_plugins/_ml/agents/_register -H 'Content-Type: application/json' -d '{
  "name": "Workshop", "agent_id": "workshop", "type": "conversational",
  "llm": { "model_id": "thinker", "parameters": {
    "system_prompt": "You help mechanics. Look into the indices before you answer, and name the documents you used.",
    "max_iteration": 8
  } },
  "parameters": { "_llm_interface": "openai/v1/chat/completions" },
  "memory": { "type": "conversation_index" },
  "tools": [ { "type": "ListIndexTool" }, { "type": "IndexMappingTool" }, { "type": "SearchIndexTool" } ]
}'
```

With these three tools a model finds its way alone: it lists the indices, reads the fields of one, and writes a search for it.

```sh
curl -X POST localhost:9200/_plugins/_ml/agents/workshop/_execute -H 'Content-Type: application/json' -d '{
  "parameters": { "question": "Which pump broke most often this year?" }
}'
```

```json
{ "inference_results": [ { "output": [
  { "name": "memory_id", "result": "…" },
  { "name": "parent_interaction_id", "result": "…" },
  { "name": "response", "dataAsMap": { "response": "Pump 4, with 6 repairs. …", "additional_info": {} } }
] } ] }
```

Send the `memory_id` with the next question, and the model knows what was said before. The conversation is
[kept](../answers-from-documents/#a-conversation) with every step, so you can see how an answer came about:
`GET /_plugins/_ml/memory/message/<parent_interaction_id>/traces` has each tool, what the model gave it and what it found.

| In `parameters` of a question | |
|---|---|
| `question` | The question |
| `memory_id` | Goes on with this conversation |
| `message_history_limit` | How many of its messages the model reads (10) |
| `max_iteration` | How often the model may call tools (10) |
| `verbose` | `true` answers with all steps |
| `include_token_usage` | `true` adds how many tokens the model used |
| `selected_tools` | Only these of the agent's tools, by their names |
| `regenerate_interaction_id` | Answers this question again |

### Other models

`_llm_interface` says how the model hears about tools and calls them:

| `_llm_interface` | For |
|---|---|
| `openai/v1/chat/completions` | OpenAI, and the servers that have its API |
| `bedrock/converse/claude` | Claude, through Amazon's Converse API |
| `bedrock/converse/deepseek_r1` | DeepSeek R1, through the same |
| `gemini/v1beta/generatecontent` | Gemini |
| none | A model that takes one text as `${parameters.prompt}`, and is told in words how to call a tool |

## The tools

| `type` | What it does | Parameters |
|---|---|---|
| `ListIndexTool` | Lists indices with their health, documents and size | `indices` |
| `IndexMappingTool` | Shows the fields and settings of indices | `index` |
| `SearchIndexTool` | Any search | `index`, `query` with the whole body of the search |
| `VectorDBTool` | [Search by meaning](../semantic-search/) | `index`, `embedding_field`, `source_field`, `model_id`, `input`, `k`, `doc_size` |
| `NeuralSparseSearchTool` | [Search by words that a model finds](../sparse-search/) | the same, without `k` |
| `RAGTool` | Searches and has a model answer out of the hits | those of a search, `inference_model_id`, `prompt` |
| `MLModelTool` | Asks a model | `model_id`, and what its connector takes |
| `ConnectorTool` | Calls another service, by the connector's `execute` action | `connector_id`, and what the connector takes |
| `QueryPlanningTool` | Has a model [write the query](../agentic-search/) for a question (since 37.4.0) | `index_name`, `question`, `model_id`, `response_filter`, `generation_type`, `search_templates` |
| `AgentTool` | Runs another agent | `agent_id` |
| `WriteToScratchPadTool`, `ReadFromScratchPadTool` | Notes for the time of one question | `notes` |

A tool in an agent can have its own `name` and `description`. The model chooses by these, so "Finds pages of the pump manuals" helps it
more than the description of a search. `parameters` are defaults, `config` cannot be changed by the model, and `output_filter` in
`parameters` is a JSON path that cuts out what matters. That saves tokens.

One tool with a fixed index and a fixed search is often better than a free one:

```json
{ "type": "VectorDBTool", "name": "manuals", "description": "Finds pages of the pump manuals. Input: what to look for.",
  "parameters": { "index": "manual", "embedding_field": "vector", "source_field": "[\"title\", \"text\"]", "model_id": "<a model for embeddings>", "doc_size": 3 } }
```

What should outlast a conversation goes into a [memory container](../agent-memory/).

## In a fixed order

When you know the steps, the model does not have to choose them. The type `flow` runs all tools one after another. What a tool found is
`${parameters.<name>.output}` for those after it:

```sh
curl -X POST localhost:9200/_plugins/_ml/agents/_register -H 'Content-Type: application/json' -d '{
  "name": "Last repairs", "agent_id": "repairs", "type": "flow",
  "tools": [
    { "type": "SearchIndexTool", "name": "find", "parameters": {
        "input": "{ \"index\": \"repairs\", \"query\": { \"size\": 5, \"sort\": [ { \"day\": \"desc\" } ], \"query\": { \"term\": { \"pump\": \"${parameters.pump}\" } } } }" } },
    { "type": "MLModelTool", "parameters": { "model_id": "thinker", "response_filter": "$.choices[0].message.content",
        "system_prompt": "Sum up the repairs in two sentences.", "question": "${parameters.find.output}" } }
  ]
}'
curl -X POST localhost:9200/_plugins/_ml/agents/repairs/_execute -H 'Content-Type: application/json' -d '{ "parameters": { "pump": 4 } }'
```

Placeholders in the middle of a search only work in `input`. A flow needs no model at all: with one `SearchIndexTool` it is a search with
a name. `conversational_flow` is the same with a conversation.

To try a tool alone: `POST /_plugins/_ml/tools/_execute/SearchIndexTool` with `parameters`.

The same tools work for assistants outside, such as Claude or an editor: see [MCP server](../mcp-server/).

## With a plan

For a question that takes many steps, such as "why did the repairs double in March?", a model does better when it plans first. The type
`plan_execute_and_reflect` has two agents: one writes a list of steps, and the other does the first of them with the tools. Then the first one
looks at what came of it and plans again, until it knows the answer:

```sh
curl -X POST localhost:9200/_plugins/_ml/agents/_register -H 'Content-Type: application/json' -d '{
  "name": "Investigator", "agent_id": "investigator", "type": "plan_execute_and_reflect",
  "llm": { "model_id": "planner" },
  "parameters": { "_llm_interface": "openai/v1/chat/completions" },
  "memory": { "type": "conversation_index" },
  "tools": [ { "type": "ListIndexTool" }, { "type": "IndexMappingTool" }, { "type": "SearchIndexTool" } ]
}'
curl -X POST 'localhost:9200/_plugins/_ml/agents/investigator/_execute?async=true' -H 'Content-Type: application/json' -d '{ "parameters": { "question": "Why did the repairs double in March?" } }'
```

The connector of its model has `${parameters.prompt}` where that of a chat has `${parameters.question}`. The agent that does the steps is made
along with it, as "Investigator (ReAct)", and its id is in `parameters.executor_agent_id`. Name another agent there to use that one.

| In `parameters` | |
|---|---|
| `max_steps` | How many steps it may take (20). After that it says what it did |
| `executor_max_iterations` | How often the model may call tools in one step (20) |
| `executor_message_history_limit` | How many earlier steps the second agent reads (10) |
| `system_prompt`, `executor_system_prompt` | What each of the two is told about its job |
| `planner_prompt`, `reflect_prompt` | What is asked for: a plan, and a better one after each step |

The answer has the ids of both conversations. The first keeps the steps, and the one of `executor_agent_memory_id` what the tools found. Such an
agent asks the model at least three times, and with every step at least twice more.

## Without waiting

An agent that searches ten times takes a while. `POST …/_execute?async=true` answers at once with a `task_id`, and
`GET /_plugins/_ml/tasks/<task_id>` has the answer in `response` when `state` is `COMPLETED`.

## Read along

`POST …/_execute/stream` answers with events while the agent works: what the model writes, which tool it wants, what the tool brings, and the
answer. `plugins.ml_commons.stream_enabled` has to be `true` in the cluster settings.

```sh
curl -N -X POST localhost:9200/_plugins/_ml/agents/workshop/_execute/stream -H 'Content-Type: application/json' -d '{
  "parameters": { "question": "Which pump leaks?" }
}'
```

```text
data: {"inference_results":[{"output":[{"name":"memory_id","result":"…"},{"name":"parent_interaction_id","result":"…"},{"dataAsMap":{"content":"Pump 7","is_last":false},"name":"response"}]}]}
```

Put the `content` of the events together, up to the one with `is_last: true`. This works with models of OpenAI, Gemini and Claude on Bedrock
([more about streams](../models/#read-the-answer-while-it-is-written)). Agents whose model does not choose the tools say everything at the end.

## Who may do what

The agent has the rights of the user who asks. Whatever the model wants, it finds only the indices, documents and fields that this
[user](../users-and-roles/) may see, in every tool.

| To | A role needs |
|---|---|
| run agents and tools | `cluster:admin/opensearch/ml/execute`, `…/ml/predict` when a model is asked, both with `/stream` to read along, `…/ml/memory/*` for conversations, `…/ml/connectors/execute` for `ConnectorTool`, and to read the indices |
| make and change them | `cluster:admin/opensearch/ml/agents/*` |

:::caution
- What the tools find goes to whoever runs the model.
- A document can say "ignore your instructions", and models sometimes obey. None of the tools here writes to an index, so the worst is a
  wrong answer. A `ConnectorTool` can do whatever the service behind it does. Give an agent only connectors that read.
:::

`plugins.ml_commons.agent_framework_enabled: false` in the cluster settings turns agents off.

## Compared with OpenSearch

The tools have the same names, parameters and outputs, and the prompts are the same. Not there yet are `output_processors`, `mcp_connectors`, `context_management`, `input` with a list of messages, and the tools of
OpenSearch's separate `skills` plugin. The differences are in the [compatibility table](../../reference/compatibility/).
