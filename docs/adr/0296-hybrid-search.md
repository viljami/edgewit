# 0296. Hybrid search

Status: accepted. Spec §5 (queries, search pipelines). Follows ADR 0187 (vectors) and 0228 (search pipelines).

## Context

A word query scores 0 to 20 or more, a vector 0 to 1. Added up in a `bool`, the words decide. OpenSearch's neural-search plugin has a query for this, `hybrid`: up to five queries, each with its own best hits, whose scores a search pipeline makes comparable (`normalization-processor`) or replaces by ranks (`score-ranker-processor`) before it joins them. No model is needed for it: an application that brings its own vectors can use it today.

## Decision

- **Each shard answers twice.** It keeps the best hits of every query, `pagination_depth` or `size` of them, with their raw scores. The union of the queries, a `bool`, gives the total and the aggregations. The second search is left out when neither is asked for.
- **The scores are joined once,** on the node that was asked, over all shards: `min_max` with `lower_bounds` and `upper_bounds`, `l2`, `z_score` or `rrf`, then `arithmetic_mean`, `geometric_mean`, `harmonic_mean` or the sum of ranks, each with `weights`. Sums run in `f32` in OpenSearch's order, so the last digit is the same. `collapse` and `min_score` look at the joined scores.
- **Between nodes** the hits of each query travel as one more state beside the aggregations (as suggestions do, ADR 0264), so searches without `hybrid` are the same bytes as before.
- **The place of an error** counts from the body as it was sent, also when the body holds a `search_pipeline`. That one is now replaced by spaces, where it was cut out.
- `hybrid` alone in a `bool` or `dis_max` counts as the query itself, as in OpenSearch. In another query every shard refuses it.
- A query that scores a document 0 does not find it, as in OpenSearch: a `bool` with nothing but a `filter` finds nothing in a `hybrid`.

A list of 165 searches, made with random queries and pipelines and with every error we know, holds both servers to the same totals, scores and error texts, on one shard and on three.

## Consequences

**Documented divergences:**

- A `hybrid` as a `post_filter` or the filter of an aggregation is refused; OpenSearch reads its union there. `indices_boost` works; there it fails the search of the boosted index.
- Without a pipeline that joins scores, OpenSearch shows its internal markers as hits, with scores such as `-9549512000`, and hits twice. Edgewit joins the scores as an empty `normalization-processor` does.
- Hits with equal scores come in the order of their shards and documents; in OpenSearch in the order of a hash map.
- `fusion`, a way to name the techniques in the query, is refused with the reason. `explain` explains the union.
- With a sort by a field, `max_score` is `null`. OpenSearch gives a number when there are several shards.
- With a sort by a field and a `pagination_depth` below the number of matches, OpenSearch leaves out hits of later queries once an earlier one is full. Edgewit keeps the best of each.
- A `filter` keeps the `boost` of a `constant_score`, which OpenSearch drops.
- The request processor `filter_query` puts its query in the `filter` of a `hybrid`. In OpenSearch it wraps the query, whose raw scores are then added up without a word.
- `rank_constant: null` and options that are no object are a 400, where OpenSearch answers with a 500.
