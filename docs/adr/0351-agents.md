# 0351. Agents

Status: accepted. Spec §4.

## Context

A processor asks a model once (ADR 0345, 0350). Many questions need more: look at which indices there are, read a mapping, search, search again with better words. In OpenSearch's ML Commons an agent does that. It has tools, most of them searches. A `flow` runs them in a fixed order, with `conversational` a language model chooses the next one until it can answer, and with `plan_execute_and_reflect` a model writes a plan first, whose steps another agent does.

ML Commons and the tools of its `ml-algorithms` module (Apache 2.0) were read, and the same requests went to OpenSearch 3.10.1 and to Edgewit, with one pretend model behind both.

## Decision

- **One new crate without IO, `edgewit-agents`:** the catalog of tools, what a tool reads from its parameters and writes as text, the prompts, the interfaces of models (`openai/v1/chat/completions`, `bedrock/converse/claude`, `bedrock/converse/deepseek_r1`, `gemini/v1beta/generatecontent`), and the turns of a chat. `edgewit-ml` keeps the agents next to the models, and `ml::agents` in `crates/edgewit` runs them.
- **Four types:** `flow`, `conversational_flow`, `conversational` and `plan_execute_and_reflect`, with the memory `conversation_index` (ADR 0350).
- **A plan is made again after every step.** `edgewit_agents::plan` writes what the model is asked and reads its plan, and a `conversational` agent does the first step of it. That agent is made with the one that plans, unless `executor_agent_id` names another. It keeps a conversation of its own.
- **Eleven tools,** those of ML Commons itself that need nothing else: `ListIndexTool`, `IndexMappingTool`, `SearchIndexTool`, `VectorDBTool`, `NeuralSparseSearchTool`, `RAGTool`, `MLModelTool`, `ConnectorTool`, `AgentTool`, `WriteToScratchPadTool` and `ReadFromScratchPadTool`.
- **Tools have the rights of the user who asks.** Every search, model, connector and conversation goes through the node's own API as that user (`internal`), so the permissions, and what roles hide, are checked where they always are. An agent can never see more than its user, whatever a model asks for.
- **The cluster manager runs agents,** because it keeps the tasks of those with `async=true`. A tool alone runs on the node that is asked. An answer in a task has at most 256 KiB, because every node keeps the tasks.
- **Everything has an end:** `max_iteration` (10) limits the calls of tools, `max_steps` (20) the steps of a plan, agents that run each other are at most 8 deep, and `message_history_limit` is at most 10,000.
- **The setting** `plugins.ml_commons.agent_framework_enabled` is on, as in OpenSearch, and turns agents and tools off.

## Verification

- Compatibility tests recorded from OpenSearch 3.10.1, for all that works without a model. CI's OpenSearch cannot reach a pretend model.
- Server tests with a pretend model that calls the tools it is told to, and unit tests for every interface. Their expected values come from the comparison above and from the source.
- A cluster test: every node runs an agent, and a user only finds what their roles let them see, also in an answer that nobody waited for.

## Documented divergences

- **Not supported:** the types `ag_ui` and `conversational_v2`; other memories; `model`, `context_management`, `output_processors`, `mcp_connectors` and `input` with messages. All are refused with a 400 that names them, when the agent is made or run.
- **Errors say what is wrong with a 400** where OpenSearch fails with a 500: a missing `question`, a text where JSON is expected.
- **`indices` of `ListIndexTool`** may be one name. OpenSearch fails with a 500.
- **`_score`** without a score is `null`. OpenSearch writes `NaN`, which is not JSON.
- **A tool without a schema** is offered to the model with one text, `input`. OpenSearch leaves a placeholder in the request.
- **Messages:** `parent_interaction_id` and `regenerate_interaction_id` must be in the conversation of `memory_id`, or it is a 404.
- **Agents that run each other without end** stop with a 400.
- **A step of a plan** for a model without `_llm_interface` comes with the usual prompt. OpenSearch sends the step alone, and the model hears nothing of its tools.
- **The task of a plan** with `async=true` has the ids of the second conversation when it is over. OpenSearch adds them after the first step.

## Consequences

- A document that a tool finds is read by the model, and can try to steer it. The model can only choose among the agent's tools, and none of them writes to an index. The guide says to keep it so with `ConnectorTool`.
- What a tool finds goes to whoever runs the model.
