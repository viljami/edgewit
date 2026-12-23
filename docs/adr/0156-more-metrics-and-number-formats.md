# 0156. More metrics, and numbers in a format

Status: accepted. Spec §5 (aggregations). Builds on ADRs 0009, 0148 and 0149.

## Context

"Which share of the requests finished within 200 ms?" is `percentile_ranks`. The mean price per item of an order is
`weighted_avg`, and the box a map zooms to is `geo_bounds`. Edgewit refused these three, `median_absolute_deviation`
and `geo_centroid`, and it ignored a `format` on a number. An order such as `{"stats.max": "desc"}` was accepted and
did nothing when the path led nowhere.

## Decision

- **One t-digest for three aggregations.** `aggs::digests` parses and answers `percentiles`, `percentile_ranks` and
  `median_absolute_deviation` from the digest of ADR 0009. The numbers must equal OpenSearch's, so the digests are
  joined where OpenSearch joins them: a lone shard's digest is reduced once, several shards' twice. For the deviation a
  lone shard's digest is read as it is, and every centroid's distance is added once per value it stands for. This
  follows the bytecode of 3.10.1.
- **The weight is an aggregation of its own.** `weighted_avg` reads two fields, while a plan reads one. The weight
  becomes a hidden sub-aggregation, collected beside the value. Several weights in one document are a 400, as in
  OpenSearch.
- **Points are sums and extremes.** `geo_bounds` keeps the extremes east and west of Greenwich, so it can choose the
  narrower box across the antimeridian. `geo_centroid` keeps two sums and a count.
- **`format` is one module.** `aggs::decimal` writes a number as Java's `DecimalFormat` does, exponents included, and
  reads one back, which `range` needs for a bound such as `"1,000.5"`.
- **An order path is checked against the plan.** `plan::order` gives OpenSearch's errors, and `measure` finds the
  number each bucket is ordered by.

## Consequences

- Nodes exchange new kinds of aggregation state. In a rolling upgrade a search with one of the five new aggregations
  can fail while a node still runs a release before this one. Other searches exchange what they did before.
- Requests that Edgewit accepted by mistake are now a 400, as in OpenSearch: an order path that leads to no number, a
  `range` bound that is no number, and a `format` on a `composite` source.
- Divergences:
  - `hdr` is a 400. It selects another sketch, HdrHistogram.
  - `script` in the value or the weight of `weighted_avg` is a 400, and `value_type` is not checked.
  - `weighted_avg` without `value` or `weight` is a 400 with OpenSearch's text for the whole request, where OpenSearch
    reports it per shard.
  - A `geo_point` in `weighted_avg`, a text that does not fit the `format`, and an order by `top_hits` have other
    error texts.
  - A date `format` that Edgewit does not know shows ISO dates.
