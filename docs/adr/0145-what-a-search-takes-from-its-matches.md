# 0145. `post_filter`, `min_score`, `terminate_after` and `indices_boost`

Status: accepted. Spec §5 (`_search`, `_count`). Builds on ADRs 0008, 0022, 0092 and 0093.

## Context

Four parts of a search body change what happens to a match after the query found it. A shop page counts every colour with an
aggregation and shows the red shirts with `post_filter`. `min_score` drops weak matches, `terminate_after` ends a search
early, and `indices_boost` puts one index's hits before another's. Edgewit refused them with a 400.

OpenSearch runs them as collectors, one inside another. From the outermost: `min_score`, then the aggregations beside
`post_filter`, then `terminate_after`, then the best hits.

## Decision

- **One loop for the four** (`search/collect/gate.rs`), in that order. A match below `min_score` is neither shown nor
  aggregated. One that `post_filter` leaves out is aggregated and not shown. The shard stops at the first hit after the last
  that `terminate_after` takes, before the aggregations see it.
- **`post_filter` alone is a `filter` of the query** when nothing aggregates, so it keeps every shortcut of a `bool`.
- **Documents go in the order they were written**, segment by segment, so `terminate_after` takes those a sort by `_doc`
  shows first.
- **The total of a search without hits** (`size: 0`, `_count`) is that of every match, although the shard stopped, when Lucene
  knows it without collecting: every document, one term, one range, one `exists`, or a `bool` that is one of these, in a
  segment without deleted documents.
- **`indices_boost` is the boost of a `bool` around the query**, so it is rounded where Lucene rounds it. Each node finds the
  indices a name, an alias or a pattern means; the first entry that names an index counts.
- **`_count?min_score=` and `_count?terminate_after=`** run the search whose total is the count.
- **Between nodes the format stays.** A shard sends that it stopped in the top bit of its total. An older node refuses a search
  with `terminate_after`, so it never meets that bit.
- **A collapsed search over several indices** keeps its groups' hits by index and `_id`. Before, a document of another index
  with the same `_id` showed as a further hit of the group.

## Consequences

- A rolling upgrade: a search with one of the four fails with a 400 on a node of an older release until that node is upgraded.
- **Documented divergences:** with `terminate_after`, `top_hits`, `filters` and `collapse` find the best of a whole bucket or
  group, not of the documents before the stop. An `indices_boost` below zero fails the search with a 400, where OpenSearch
  answers without the shards of that index.
