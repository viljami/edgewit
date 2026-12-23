# 0213. Text statistics summed over the nodes

Status: accepted. Spec §5. Builds on ADRs 0019 and 0022; replaces their divergence for `dfs_query_then_fetch`.

## Context

`search_type=dfs_query_then_fetch` scores text with the statistics of every searched shard. Each node of a cluster knew
only its own shards, so the same document scored differently with the shards spread over other nodes. OpenSearch asks
every shard for its statistics first, in a phase of its own.

## Decision

- **Two phases.** Each node compiles the search's query and `rescore` queries on its shards and notes every count they look
  up to score with: the documents that hold a term, a field's documents and tokens. The coordinating node adds these up.
  The search then runs with the sums, and a node reads its own shards only for what nobody noted.
- **Counts are noted where they are looked up** (`Context::counted`), not read from the query. So a new kind of query cannot
  be forgotten, and a node scores with exactly what it counted.
- **On a new transport path,** for both phases, with the restricted user's identity (ADR 0040). While a node older than 12.1
  is in the cluster, each node scores with its own shards, as before.
- **A node that does not answer the first phase counts nothing.** The second phase finds another copy of its shards, or
  reports them in `_shards.failed`.

## Consequences

- Three nodes score a text query as one shard with the same documents does.
- The search asks each node twice, and compiles its queries twice. A search on one node, or without `dfs`, asks once.
- A scroll and a point in time still sum per node, and so do the searches behind `top_hits` and `collapse`'s `inner_hits`.
- A `fuzzy` query looks up only the terms it finds on a shard, as in OpenSearch.
