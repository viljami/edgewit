# 0017. `top_hits` and `collapse` run as searches over the documents of each group

Status: accepted (#153, T-153). Spec §5 (aggregations, field collapsing). [ADR 0242](0242-collapse-in-one-pass.md) replaces what it says about `collapse`.

## Context

Ruuvi Home Lite shows the latest reading of each sensor. Without `top_hits` or `collapse` it takes one `terms`
aggregation and then one sorted search per sensor (findings row 5). The aggregation engine (ADR 0009) reads columns
of matching documents a block at a time; keeping the best documents of every bucket there would need sort keys and
stored documents inside its states.

## Decision

- **`top_hits`** is parsed with the aggregations (its body is a search body's `from`, `size`, `sort` and `_source`)
  and taken out of the tree before the engine runs. Once the buckets are rendered, each `top_hits` runs as a search of
  the request's query plus its buckets' keys as filters: a `term` for a `terms` bucket, a `[key, key + interval)`
  range for `histogram` and `date_histogram` (calendar intervals use the calendar's next key), `from`/`to` for
  `range`. Sorting, paging and `_source` therefore behave exactly as in `_search`.
- **`collapse`** runs three steps: a `terms` aggregation on the field (up to 65 535 values, `search.max_buckets`)
  gives the values and the total; a size-one search per value finds its best document by the request's sort; the
  request then runs over those documents (an `ids` filter), so `from`, `size`, `sort` and `_source` apply to the groups.
  Each hit gets `fields.<field>`, and each `inner_hits` entry is one more search of the group.

## Consequences

- Cost grows with the number of buckets or groups: one search each. For the motivating case (tens of sensors) that is
  a few milliseconds; a `top_hits` under a `terms` of thousands of buckets is as slow as that many searches.
- A document id shared by two indices of one collapsed search can show in both groups' place; the oracle tests use one
  index.
