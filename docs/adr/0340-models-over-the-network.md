# 0340. Models over the network

Status: accepted. Spec §4 and §6 (`_plugins/_ml`, `ml.*`). Uses ADR 0194 (connections that are checked) and ADR 0069 (signatures).

## Context

Search by meaning, reranking and answers from documents all ask a model. OpenSearch reaches models through its ML Commons plugin: a connector says how a server is called, a model names a connector, and `_predict` calls it. Edgewit had `knn` (ADR 0187), but the vectors had to come from outside.

A model over the network costs the node no memory and the image little, so it comes before models that run inside Edgewit.

## Decision

- **`edgewit-ml`** holds the rules, without HTTP: connectors, models, groups, tasks, the requests that a call makes and what the answers mean. It is written after ML Commons 3.10, and its answers were compared with a running OpenSearch 3.10.1.
- **`edgewit-find`** searches a list of documents in memory. Alerting had that code; `_plugins/_ml/…/_search` needs the same.
- **One file.** `_ml/ml.json` holds everything, is part of the cluster's metadata, and is read by each call. Its 10 MiB and 10,000 entries of a kind are far above what a small machine has. The last 200 tasks are kept.
- **Any node calls.** Changes go to the cluster manager. A call goes out from the node that was asked, because the model does not live on any node.
- **Where calls may go.** A connector's URL must fit `plugins.ml_commons.trusted_connector_endpoints_regex`, when it is saved and again when a call has filled in its parameters. Private addresses need `…connector.private_ip_enabled`, and are checked after the name is resolved, on the address that is connected to. Link-local addresses, where clouds hand out credentials, stay denied even then, as do those of `ml.host_deny_list`. Redirects are not followed.
- **Credentials** are stored in a file that only Edgewit's user can read, encrypted with encryption on disk, and never shown, not even to an administrator. OpenSearch encrypts them with a key that it keeps in an index beside them, which adds no protection against whoever reads the disk.
- **`aws_sigv4`** signs with the code of the S3 repositories, for any service.

## Consequences

- The next steps, vectors made while indexing and the `neural` query, call `ml::predict::outputs`.
- **Documented divergences.** What OpenSearch does with a script in Painless is refused when the connector is saved (`pre_process_function`, `post_process_function`): the built-in functions work. A request that is not JSON is refused before it is sent. A call does not show the model as `DEPLOYED`. `model_access_control_enabled` and `connector_access_control_enabled` cannot be turned on, because they would promise a protection that is not there. `google_cloud`, `mcp_sse`, `mcp_streamable_http`, rate limits, guardrails and `interface` are refused by name. `max_connection` is kept and has no effect: each request has its own connection.
- A call has 100 MiB for its answer. There is no limit on the calls that run at once besides those on requests.
- Batches, streams, `_stats`, `_profile`, training and `_execute` are not there.
