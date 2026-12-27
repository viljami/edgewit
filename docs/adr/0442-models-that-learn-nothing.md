# 0442: Trained vector models that learn nothing

- Date: 2026-12-27
- Changes: [ADR 0187](0187-vector-search.md), [ADR 0363](0363-warming-up-vectors.md), [ADR 0401](0401-counts-and-lists-for-operators.md)

## Context

OpenSearch's k-NN plugin has methods that must see vectors before they can index any: `ivf` learns clusters, `pq` learns codes. The
result is a model, which `_plugins/_knn/models` trains and keeps, and which a `knn_vector` field names with `model_id` in place of
`dimension`, `space_type` and `method`. Edgewit refused such fields, so an index with one could not move over, and every tool
that trains first stopped at its first request.

Edgewit compares every vector (ADR 0187). It has no clusters to choose from and no codes to look up.

## Decision

- **A model is what its request says of the vectors:** dimension, data type, space, and whether its encoder saves so much
  that Edgewit keeps sketches (`8x` and more, as for a field with that `compression_level`). Nothing is learned and
  `model_blob` is empty. The checks are OpenSearch's: the parameters, the field, and whether there are enough
  vectors for the clusters and the codes.
- **Training happens in the request,** on the cluster manager, one model at a time. The model is `created` or `failed` when the
  answer comes, never `training`. A second request waits, where OpenSearch refuses it with `Cluster does not have capacity
  to train`.
- **A model is a document** of the hidden index `.opensearch-knn-models`, with OpenSearch's fields, so `_search` is a search.
- **What fields need is metadata of the cluster,** in `<data_dir>/vector_models.json`. It is published and snapshotted with
  the other metadata files, so every node knows it without a search.
- **A field keeps what its model gave it,** as soon as both are there, in whichever order they come. Models never change, so this
  cannot go stale. A restored index is written anew, so its model must be there first: trained again, or restored with
  `include_global_state`. Without it the restore fails and leaves no index.
- **A model that a field names cannot be deleted** (409), and a document for a field without a trained model is refused.
- **Rights are those of OpenSearch:** `cluster:admin/knn_{training_job_router,training_job_route_decision_info,training_model,get_model,delete_model,search_model}_action`.
  Whoever trains also needs to read the index with the vectors, and only the vectors that the user may see count.

## Differences that stay

- A model that OpenSearch trained cannot be brought along as a document. Train it again; it takes one request.
- The `error` of a failed model has no name of a C++ function or file. OpenSearch cannot use the metadata of a failed model whose
  error has commas, and answers a write to its fields with a message about that; Edgewit says that the model is not created.
- `training_memory_usage` stays 0, `search_size` is checked and changes nothing.

## Consequences

- A `knn` search on such a field is exact, and takes as long as on any other field. `nprobes` does not make it faster.
- An application can keep its OpenSearch setup, training included, and drop the training later without a change of results.
