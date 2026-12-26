# 0353. The memory of agents

Status: accepted. Spec §4.

## Context

A conversation (ADR 0350) keeps what was said, word by word. An assistant that talks to somebody for months needs something else: what matters out of all that, found again when it fits a question. In OpenSearch's ML Commons that is a memory container. Messages or data go in, a language model finds the facts in them, compares them with the facts that are known, and adds, changes or removes some. The facts are found by what they mean.

ML Commons (Apache 2.0) was read, and 179 requests went to OpenSearch 3.10.1 and to Edgewit, with the same pretend models behind both.

## Decision

- **One new crate without IO, `edgewit-agent-memory`:** what a container is, its indices, what a model is asked and how its answer is read, what changes, and what a search looks like. `ml::containers` in `crates/edgewit` sends the requests.
- **The same indices as in OpenSearch,** with the same names, mappings and pipelines: `.plugins-ml-am-memory-container` for the containers, and for each prefix `…-memory-sessions`, `-working`, `-long-term` and `-history`. A dump of one cluster works in the other. The indices can be the user's own with `use_system_index: false`.
- **The prompts of OpenSearch, word for word,** so that a model that works there works here. `parameters.llm_result_path` says where an answer has its text, as there.
- **Learning happens after the answer** to the request that adds something. Each strategy asks the model for facts, looks for facts like them in the same namespace, has the model decide, and writes what it decided with one `_bulk`. The history keeps each change, and each failure with its reason.
- **Everything goes through the node's own API** (`internal`). The indices of the node are read and written as the node, after the container was checked. Models, and indices of the user's own, are used with the rights of the user who asks.
- **Who may use a container:** its owner, an administrator, and whoever has one of its `backend_roles` (without any: one of its owner's). Only the owner and an administrator delete it. Each memory in it belongs to who added it. Searches there have no part that could look past that (`ml::narrow`, as for conversations).
- **`neural` queries in the node's own requests** are answered by their models too: `internal::Api` puts `neural_queries` before the API that it hands out. Until now only requests from outside had this, so the tools of agents (ADR 0351) could not search by meaning.
- **The setting** `plugins.ml_commons.agentic_memory_enabled` is on, as in OpenSearch, and turns containers off.

## Verification

- Compatibility tests recorded from OpenSearch 3.10.1, for all that works without a model. CI's OpenSearch cannot reach a pretend model.
- Server tests with pretend models that find facts, change them and fail. Unit tests hold the prompts, the changes and the searches to what OpenSearch sent in the comparison above.
- Cluster tests with security on: every node knows a container, and a user gets only at the own ones and at the own memories, whatever they ask.

## Documented divergences

- **Not supported yet:** retention (`retention_policy`, `pinned`, `_retention/…`). It is refused with the 403 that OpenSearch has while its setting is off, which is the default there.
- **The model can only change or remove facts that it was shown.** OpenSearch follows any id that the model writes.
- **Each entry of the history names its own fact.** OpenSearch mixes the ids up when one answer adds, changes and removes.
- **Every failure to learn is in the history** with its reason. OpenSearch only logs some.
- **A memory has to be in the container of the request,** or it is a 404. OpenSearch shows one of another container that shares the index.
- **A conversation with the same id that somebody else began** stays as it is. OpenSearch changes its time.
- **A fact with a new text gets a new embedding.** OpenSearch keeps the old one, so the fact is found by what it used to say.
- **The filters of a search by meaning** count before the nearest facts are taken, so there are as many as asked for. OpenSearch filters afterwards and can find fewer, or none.
- **An addition without a namespace** is kept, and a 500 in OpenSearch. A strategy without a type, and a search of a kind of memory that the container does not keep, are a 400 in place of a 500.

## Consequences

- Each addition with `infer: true` costs up to two calls of the language model for each strategy, one for a new conversation, and up to `max_infer_size` searches with an embedding each. They run one strategy after another, so a small machine is not flooded.
- What users say goes to whoever runs the model. The guide says so.
- A node that stops while it learns forgets that it wanted to. What was said is kept, and can be added again.
- Permissions protect the indices only as far as roles do: a user who may read `.plugins-ml-am-*` reads all memories, as with conversations (ADR 0350).
