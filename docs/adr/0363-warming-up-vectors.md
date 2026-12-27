# 0363. Warming up vectors

Status: accepted. Spec §5 (search). Amends ADR 0187.

## Context

After a restart the vectors of an index are on disk only. Edgewit compares every vector (ADR 0187), so the first `knn` query reads them all: 154 MB
for 100,000 vectors of 384 dimensions, which an SD card takes seconds for. OpenSearch's k-NN plugin has the same problem with its graphs and answers it
with `GET /_plugins/_knn/warmup/{index}`, and lets go of them with `POST /_plugins/_knn/clear_cache/{index}`.

## Decision

- **`warmup` reads the vectors, and their sketches, of every copy** of the shards of the indices, on every data node. They stay in the page cache of the system,
  which gives the memory back when others need it. One number of each page is read, not all of them.
- **`clear_cache` checks the indices and answers.** Edgewit keeps no vectors in memory of its own, so there is nothing to let go of.
- **Both answer like OpenSearch**, with the copies in `_shards`, and refuse indices without `index.knn` with its 500
  `k_n_n_invalid_indices_exception`. They need its permissions, `cluster:admin/knn_warmup_action` and `cluster:admin/clear_cache_action`.
- **`_plugins/_knn/stats` and `_plugins/_knn/models` stay out.** They are about the graphs and the training of the native libraries, which Edgewit does
  not have.

## Consequences

- Vectors that do not fit into memory push each other out, and a warm-up of them is of no use. `mode: on_disk` keeps what must be read small.
- `_shards.total` counts replicas that are on no node too, as Edgewit's other answers about copies do.
