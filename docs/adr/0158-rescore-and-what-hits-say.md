# 0158. Rescore, and what hits say of the queries that found them

Status: accepted. Spec §5 (search body). Builds on ADRs 0045, 0106 and 0117.

## Context

A cheap query finds the candidates and a costly one orders the best of them: that is `rescore`. Edgewit refused it. It
also accepted `_name` and `explain` in a search and answered nothing for them, so a client could not tell which clause
found a hit. And it capped every index at 10,000 hits, while OpenSearch lets each index set the cap.

## Decision

- **Each shard scores its own best hits again,** as in OpenSearch: `window_size` hits per shard (10 by default), one
  rescorer after the other, then the shard's order is final. A shard keeps as many hits as the largest window needs.
  With `rescore`, `sort` other than by `_score`, `collapse` and scrolls are refused with OpenSearch's errors.
- **A hit remembers which rescorers scored it** in a bit set, so `explain` repeats the arithmetic and does not guess it.
- **Named queries are gathered while the body is parsed.** The parser already visits each clause once; it notes a
  clause's `_name` in a list that the request opened. Queries inside `nested` belong to the `inner_hits` of that
  `nested`. Only the hits of the answer are matched against the list, so a search without `_name` costs what it did.
- **`explain` uses the code of `_explain`** on the hits of the answer. The `dls` filter of a role is left out, because
  it may name what the user is not to know.
- **The windows are index settings:** `max_result_window` (10,000), `max_rescore_window` (as large as
  `max_result_window`), `max_inner_result_window` (100), `max_docvalue_fields_search` (100), `max_slices_per_scroll`
  and `max_slices_per_pit` (1024). Every shard checks its own index's.

## Consequences

- Requests that Edgewit accepted by mistake are now refused as in OpenSearch: over 100 `docvalue_fields`, a slice `max`
  over 1024, and `top_hits` past 100.
- In a rolling upgrade, a node of an earlier release answers `rescore` with a 400 and leaves `matched_queries` and
  `_explanation` out of its hits.
- Divergences:
  - A negative `window_size` is a 400; OpenSearch answers 500.
  - `_node` in a hit with an explanation is always `edgewit`.
  - An explanation leaves out the filter of an alias, the check for nested documents and the step for
    `indices_boost`. A numeric `terms` reads `n:(3 4 5)`.
  - `include_named_queries_score` works in the body too, where OpenSearch reads and ignores it.
  - A `_name` that is `null` or an object is ignored; OpenSearch answers 500.
  - `docvalue_fields: ["*"]` counts as one field, not as those it matches.
  - `inner_hits` refuses `explain`. (It takes it since ADR 0507.)
  - `_reindex` and the by-query APIs read in batches that `max_result_window` does not limit.
