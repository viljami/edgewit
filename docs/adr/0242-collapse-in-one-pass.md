# 0242. `collapse` in one pass, and buckets past 65,535

Status: accepted. Spec §5 (field collapsing, aggregations). Replaces the part on `collapse` of ADR 0017, and the first decision of
ADR 0092. Changes how ADR 0035 and ADR 0123 order and cap the buckets of `composite` and `multi_terms`.

## Context

A `collapse` ran one search for each value of the field to find its best document (ADR 0017). 80,000 values took 47.7 s in a debug build.
A `terms` aggregation gave the values, so those past the 65,535th were left out without a word, and so were the documents without a value,
which are one group in OpenSearch. `search_after` was refused, and `terminate_after` and a changing `normalizer` gave other groups than
OpenSearch.

`composite` and `multi_terms` run as a chain of `terms` aggregations, one for each source. Each kept 65,535 values too: the pages of a
`composite` ended early. Both ordered addresses, and dates with a `format`, as the texts they show: `10.0.0.10` came before `9.0.0.1`.

## Decision

- **The collector of the hits knows the groups.** It reads the value of a match from the column, and keeps the best hit of each group:
  - A segment tells texts apart by their number in its dictionary, and names them once, for the hits it kept.
  - Documents without a value are the group `null`. Their hit shows no value in `fields`.
  - The best hits of a segment, a shard and a node are reduced as those of any search, with one more rule: one of each group.
  - A search by the order of writing cannot stop at `size` matches, because they may all be of one group.
- **Aggregations, `post_filter`, `min_score` and `terminate_after`** see what they see without `collapse`.
- **`inner_hits` stay searches of their own,** one for each group shown, and take what those of OpenSearch take: `docvalue_fields`, `fields`,
  `highlight`, `version`, `seq_no_primary_term`, `explain` and a `collapse` of their own too.
- **`search_after` works where OpenSearch takes it:** when the field of the `collapse` is the only sort.
- **The sources of a chain have no cap.** Memory for them is counted as for any aggregation, `composite` keeps the page asked for, and
  `search.max_buckets` counts the buckets of the answer.
- **Buckets are ordered by their values,** not by the texts shown.

## Consequences

- 80,000 values take 0.2 s, in the debug build that took 47.7 s.
- Documents of two indices with the same `_id` are no longer mistaken for each other.
- Edgewit still collapses on types that OpenSearch refuses: `scaled_float`, `boolean`, `date`, `ip` and `wildcard`. A document with several values
  is in the group of the least one, where OpenSearch fails.
- With `search_after`, OpenSearch skips documents that cannot be hits before anything counts them: `hits.total` and the aggregations
  miss them, and the group without a value may be missing. Edgewit counts them all and shows the group.
