# 0372. What nodes count of neural search

Status: accepted. Spec §4.

## Context

OpenSearch's Neural Search plugin counts how often its processors and queries run, and how many pipelines have them:
`_plugins/_neural/stats`, with or without nodes and names. Learning to rank (ADR 0347) has `_plugins/_ltr/stats`, which Edgewit answered
for the node that was asked only, and not for named nodes. Six requests were missing.

Neural Search and Learning to Rank (both Apache 2.0) were read. The same 25 writes, simulations and searches went to OpenSearch 3.10.1 and
to Edgewit, and after each the change of every count was compared.

## Decision

- **Nothing is counted until `plugins.neural_search.stats_enabled` is `true`,** as in OpenSearch: until then the requests are answered with
  403 and `Stats endpoint is disabled`. What was counted is forgotten when it goes off.
- **A processor knows what it is counted as from its configuration.** The new crate `edgewit-neural-stats` maps a type and its options to
  names (`usage`), for stored pipelines and for runs alike, so the two cannot disagree. It keeps the counts of a node by the minute
  (`counts`) and writes answers (`answer`).
- **`edgewit-core` says what ran, and `edgewit` counts it.** A pipeline that waits for a model runs again from its beginning, or from the
  processor that waits; only the run that goes through counts.
- **Queries are counted where the client asked,** once each: `neural` and `neural_sparse` by the layer that asks their models, `hybrid`
  before its search pipeline.
- **In a cluster each node tells all it knows, and the one that was asked writes the answer.** Sums and `minutes_since_last_event` need the
  numbers of all nodes, whatever the request wants to see of them.
- **`_plugins/_ltr/stats` asks every node too,** and takes nodes by id, name or pattern.

## Verification

- Compatibility tests recorded from OpenSearch 3.10.1: all names, each parameter, named nodes, and what is refused. Counts are left out of
  them, because other tests search the same OpenSearch meanwhile.
- Server tests of 15 requests with the counts that OpenSearch had after them, of the counts of pipelines, and of the setting.
- A cluster test in which each node searches, and each answers for all.

## Documented divergences

- **Every document counts as one run of `text_embedding` or `sparse_encoding`.** OpenSearch counts one for each `batch_size` documents of a
  `_bulk`. Without `batch_size` that is the same.
- **A query that is refused for a wrong option is not counted.** OpenSearch counts it before it reads its options.
- **`hybrid_fusion_enabled` is `false`:** Edgewit's `hybrid` queries have no `fusion`.
- **What Edgewit does not have stays at zero:** `sparse_vector` and `semantic` fields with their memory, semantic highlighting, agentic
  queries and their processors, and the processor for maximal marginal relevance.
- **Ids of nodes** have 20 characters in Edgewit and 22 in OpenSearch. Both lengths name a node, and anything else in their place is passed
  over, as in OpenSearch.

## Alternatives

- **Counters for the whole process,** as for vectors (ADR 0401): tests in one process would see each other's, and so would the nodes of an
  embedded cluster.
- **Counting by the name of the processor only:** OpenSearch counts techniques and algorithms apart.

## Consequences

- With the setting off, a pipeline that has such a processor costs one look at the setting. On, a lock for a moment.
