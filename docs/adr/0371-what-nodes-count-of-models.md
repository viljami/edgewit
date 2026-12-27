# 0371. What nodes count of their models

Status: accepted. Spec §4. Closes issue 787.

## Context

Whoever runs models (ADR 0340, 0342) and agents (ADR 0351) wants to know whether they are called, how often that fails and how long it takes.
OpenSearch has `_plugins/_ml/stats` and `_plugins/_ml/profile` for that. Fourteen requests of ML Commons were missing that need no new
machinery: these two in all their forms, a conversation that begins before anything is said, and the first names of `_register`, `_deploy`
and `_undeploy`, which old clients still use.

ML Commons (Apache 2.0) was read, and the same requests went to OpenSearch 3.10.1 and to Edgewit.

## Decision

- **Counts are kept in the memory of each node and begin at zero when it starts,** as in OpenSearch. `edgewit_ml::stats::Counts` has them by
  function and by model: registered, deployed, undeployed, called, executed, and how often each failed. A model that is removed takes its
  counts along, so they cannot grow without end.
- **Calls are counted in `ml::predict::ask`,** which everything goes through: requests, pipelines, searches and agents.
- **Times are those of the last 100 calls of each model,** as in OpenSearch. `model_inference_stats` is what the model took, and only for calls
  that it answered; `predict_request_stats` is the whole request, also of one that failed. A new deployment begins anew.
- **`edgewit-ml` reads requests and writes answers** (`stats`, `profile`), and `ml::stats` and `ml::profile` say what this node knows.
- **In a cluster every node answers for itself** (`Kind::NodesStats`, ADR 0397). The numbers of the cluster are the same from each, so answers
  are laid over each other instead of added up.

## Verification

- Compatibility tests recorded from OpenSearch 3.10.1: a model from its registration to its end with both APIs, the numbers that each path
  shows, what is refused, and conversations that begin.
- Unit tests of requests, counts and percentiles. Server tests of calls that work and fail, of agents, tools and of a model inside Edgewit. A
  cluster test in which every node has called the same model.

## Documented divergences

- **`ml_jvm_heap_usage` is left out:** Edgewit has no heap of Java, and its `_nodes/stats` has no `jvm` either. The name can be asked for.
- **`ml_circuit_breaker_trigger_count` is always 0.** A model that does not fit in `ml.model_memory_mb` is refused, and counts as a failure.
- **`predictor` is left out,** which in OpenSearch is the name and the address of a Java object.
- **The failures of a model are counted.** OpenSearch shows `ml_action_failure_count` for a model, but never raises it.
- **`ml_connector_count` alone is the number of connectors.** OpenSearch answers 0, unless `ml_model_count` is asked for too.
- **The status of an index** is `green` when there is something of the kind and `non-existent` when there is nothing. Edgewit keeps all of it
  in one file.
- **A model behind a connector is on every node,** so all of them show it, whatever `worker_nodes` says.

## Alternatives

- **The metrics of Prometheus** (`_prometheus/metrics`): they can take these counts later, but Dashboards and clients of ML Commons read
  `_plugins/_ml/stats`.
- **Counts in an index:** a write for each call.

## Consequences

- A call costs a lock for a moment, twice.
