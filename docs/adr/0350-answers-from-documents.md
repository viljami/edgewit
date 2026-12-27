# 0350. Answers from documents, and conversations

Status: accepted. Spec §4.

## Context

People ask questions, and a search gives them hits. With a language model behind a connector (ADR 0340) the hits can become an answer in sentences, with the hits as its sources. OpenSearch does this with the response processor `retrieval_augmented_generation`. For follow-up questions it keeps conversations, which `_plugins/_ml/memory` creates, lists, changes, searches and removes.

ML Commons and its parts `memory` and `search-processors` (Apache 2.0) were read, and the same 186 requests went to OpenSearch 3.10.1 and to Edgewit, with one pretend model behind both.

## Decision

- **The processor is a step that waits,** as `rerank` and `ml_inference` are (ADR 0343, 0345). `search_pipeline::response::rag` in `edgewit-core` writes the prompt and reads the answer without IO. What it needs from outside it wishes for: what was said before (`Wish::History`), an answer (`Wish::Generated`) and a place for it (`Wish::Remembered`). `crates/edgewit` grants the wishes.
- **The prompt is OpenSearch's,** with its default instructions, so a model says the same behind both. `llm_model` picks the form: `bedrock/…` and `cohere/…` get one text as `inputs`, `bedrock-converse/…` the messages of the Converse API, and all others the messages of a chat as OpenAI has them. `llm_response_field` names the field that has the answer of any other model.
- **Conversations are documents** in OpenSearch's two indices, `.plugins-ml-memory-meta` and `.plugins-ml-memory-message`, hidden, with its fields. So they are in snapshots and replicated, and lifecycle policies and `_delete_by_query` work on them. No file and no new store.
- **Every node serves them.** Requests are not sent to the cluster manager, unlike other changes below `_plugins/_ml`.
- **With security on, a conversation is only there for the user who began it.** Others get OpenSearch's 401, whatever their roles are, and a search finds only their own. A search there takes only the parts that show nothing beyond the documents found: no aggregations, no suggestions, no queries that read other indices or ask a model.
- **A search needs permission for all it does:** `cluster:admin/opensearch/ml/predict`, and with a conversation also `…/ml/memory/interaction/list` and `…/create`.
- **The settings** `plugins.ml_commons.memory_feature_enabled` and `…rag_pipeline_feature_enabled` are on, as in OpenSearch, and turn it off.
- **`question_rewrite` is accepted and does nothing,** which is what it does in OpenSearch.

## Verification

- 29 compatibility tests, recorded from OpenSearch 3.10.1.
- Server tests with a pretend model for each of the four forms, and a cluster test with two users.

## Documented divergences

- **Earlier messages:** the model gets the latest `message_size` (10) messages, the oldest first. OpenSearch gives it the first ones of the conversation, the newest first, so that it forgets what was said last.
- **Line breaks** in `inputs` are line breaks. OpenSearch writes a backslash and an `n`, and puts backslashes before quotes.
- **Errors say what is wrong with a 400** where OpenSearch fails with a 500: a hit without a field of `context_field_list`, `llm_messages` that cannot be read, no name of a model, a feature that is off. With the memory feature off, `_plugins/_ml/memory` is a 403.
- **An error of the model** is in `error` also in a conversation, and is not kept. OpenSearch fails the search.
- **A number in `llm_response_field`** is no answer.
- **A conversation that is not there** is a 404 also before there was any.
- **`{"name": 7}`** in a change of a conversation is a 400.
- **Searches of conversations** have no aggregations when security is on.
- **`timeout`** is read and has no effect. The connector's `client_config` says how long a model may take.

## Consequences

- The hits, the question and the conversation go to whoever runs the model. The guide says so.
- A document can contain text that is meant to steer the model. Whoever writes to an index can change what its answers say. The guide says so too.
- Conversations stay until they are removed. The guide shows how.
