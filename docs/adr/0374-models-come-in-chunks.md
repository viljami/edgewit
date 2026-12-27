# 0374. Models come in chunks

Status: accepted. Spec §4. Extends ADR 0342.

## Context

A model that runs inside Edgewit came from an address that the node could reach, or from a file on its disk. Clients such as `opensearch-py-ml`
can also send it themselves: `_register_meta` says what it is and how many chunks there are, and `upload_chunk/{number}` brings each of them,
at most 10 MB.

## Decision

- **Chunks are documents,** in the hidden index `.plugins-ml-model-chunk`, by model and number. An index is what a cluster copies and moves
  already, and a node that joins later can still put the model together. OpenSearch keeps them in `.plugins-ml-model`.
- **`_ml/ml.json` has only the description,** with `total_chunks`. The state is `REGISTERING` until the last chunk is there, and then
  `REGISTERED`.
- **A node puts the archive together when it needs the model** (`ml::local::chunks::gather`), checks its SHA-256 against
  `model_content_hash_value` and unpacks it like one that it fetched.
- **The old names work too:** `models/meta` and `models/{id}/chunk/{number}`.
- **It is off until `plugins.ml_commons.allow_registering_model_via_local_file` is on,** as in OpenSearch.
- **The chunks go with the model.**

## Verification

- Compatibility tests recorded from OpenSearch 3.10.1 of what is refused. Server tests of a whole model under both names, of a missing chunk, of
  another archive than announced, and of chunks that go. A cluster test in which each chunk goes to another node, and every node runs the model.

## Documented divergences

- **A missing chunk or a wrong hash shows when the model is deployed,** as in OpenSearch, which says so only in the task.
- **`ml.model_memory_mb` has to be set,** or `_register_meta` is a 400: Edgewit would take a model that it cannot run.

## Alternatives

- **Files on each node:** a chunk would have to be copied to all of them, and again to each that joins.
- **Chunks in the metadata of the cluster:** it is limited to 10 MiB, and each change is sent whole.

## Consequences

- Chunks take a third more space than the archive, in base64, until the model is removed.
