# 0430. Workflows that set things up

Status: accepted. Spec §4. Uses ADR 0340 (models), 0351 (agents) and 0195 (what the cluster manager runs).

## Context

A search by meaning needs a connector, a model, an ingest pipeline that names the model, and an index that names the pipeline. Each request
needs an id from the one before. OpenSearch's Flow Framework keeps all of it as one template under `_plugins/_flow_framework`, carries it out,
and takes away what it made. Its code (Apache 2.0) was read, and its answers were recorded from OpenSearch 3.10.1.

## Decision

- **A new crate, `edgewit-flow`, has the rules without IO:** what a template may say, the order of its nodes, what each of the 21 steps
  gets and asks for, what a changed template does again, and the state. `edgewit::flow` has the API, the file and the requests.
- **Each step is a request to the API of the cluster, with the rights of the user who asked.** A workflow can do nothing that its user
  cannot do, and a step refuses what the API refuses.
- **The cluster manager carries workflows out,** one step after another, beside the request that started them. Whoever asks for a state asks the
  cluster manager. A workflow that was being carried out when the cluster manager went away is `FAILED`.
- **Templates and states are in `_flow/flow.json`,** at most 10 MiB, published to the cluster like the models. Credentials are in it as in the
  connectors, so only the user of the process reads the file. No answer and no search shows them.
- **Edgewit brings 16 of the 21 templates of OpenSearch (`use_case`)** in its own words, made of shared steps in one file. They have the
  names, parameters and defaults of OpenSearch.

## Verification

- Unit tests with mutants for all of `edgewit-flow`. Server tests with a model server: an agent with its tool, connector and model; a hybrid search from
  a use case; restarts; time limits.
- A cluster test in which a user has a workflow carried out through a node that is not the cluster manager, with that user's rights.
- Compatibility tests recorded from OpenSearch 3.10.1.

## Documented divergences

- **Steps are carried out one after another.** OpenSearch carries out side by side those that do not wait for each other, so the order of
  `resources_created` can differ. After a step that fails, no other begins.
- **`${{ }}` is filled in everywhere,** also deep inside `configurations`, and also when the request waits. OpenSearch 3.10.1 loses the
  parameters of the request when it has `wait_for_completion_timeout`.
- **`node_timeout` holds for every step.** OpenSearch lets `noop` sleep longer.
- **`PUT …/{id}?provision=true` carries the workflow out,** as the documentation says. OpenSearch 3.10.1 only changes the template.
- **A workflow that is being carried out cannot be deprovisioned (400),** since a step could make something after the removal.
- **A `node_timeout` that is no time says so,** where OpenSearch only says that the validation failed.
- **Not shown:** `user` in a template, `provisioned_by` in what a workflow made. `filter_by_backend_roles` is not there.
- **The names of models and groups are checked when the step is carried out,** not when the template is kept.
- **Left out:** the templates for `multimodal_search` and `multimodal_search_with_bedrock_titan` (Edgewit has no `text_image_embedding`
  processor), and for `agentic_search_with_flow_agent`, `agentic_search_with_conversational_agent` and `conversational-search-with-bedrock-rag-tool`
  (there is no agentic search, and the last one needs a retired model).

## Alternatives

- **Calling the functions behind the API instead of the API:** every permission, limit and routing rule would have to be repeated.
- **Steps side by side:** faster by the time of one model, but what a failure leaves behind would depend on chance.

## Consequences

- A new kind of step is an entry in `steps.rs` and an arm in `act.rs`.
