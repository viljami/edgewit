# 0148. Pipelines over the finished buckets

Status: accepted. Spec §5 (aggregations). Builds on ADRs 0009, 0027, 0093 and 0149. Replaces what ADR 0027 says of
pipelines and of scripts.

## Context

A dashboard shows the ten busiest hosts whose error rate is above 5% (`bucket_script`, `bucket_selector`,
`bucket_sort`), and the busiest hour of the day (`max_bucket`). Edgewit had the five pipelines Grafana sends, computed
while a histogram or `terms` rendered its buckets. There it knew one bucket list: a pipeline could not read inside a
bucket, choose among the buckets, or stand beside them. OpenSearch has 15 pipelines; the ones missing were
`bucket_sort`, `bucket_selector`, `serial_diff` and the seven `*_bucket` ones.

## Decision

- **Pipelines run last, on the rendered answer.** Once the shards are reduced, and `top_hits` has filled its buckets,
  `aggs::pipeline::run` walks the aggregations and the JSON together, the deepest level first, as OpenSearch's
  `reducePipelineAggs` does. A parent pipeline changes the buckets it stands in, a sibling adds a result beside them.
  The shards know nothing of pipelines, so nodes exchange what they did before.
- **The request puts them in order.** `arrange` sorts each level's pipelines by the paths they read and collects every
  mistake into one `action_request_validation_exception`, as OpenSearch does: a missing path, a cycle, a parent that is
  no histogram.
- **A path resolves on the JSON.** `path` steps through sub-aggregations, single buckets, a named bucket (`tags['a']>s`),
  `_count`, `_key`, `_bucket_count`, and one value of a metric with several (`st.max`, `p.99`).
- **A script is a larger subset of Painless, still no language runtime.** `aggs::script` reads numbers, `params`,
  arithmetic, comparisons, `&&`, `||`, `!`, `?:`, `if`, `else`, `return`, and the functions of `Math`. Whole numbers stay
  whole, so `7 / 2` is 3. `lang: expression` takes the same with bare names. A script has at most 500 parts and 80
  levels, so a request cannot exhaust the stack.
- **`format` is Java's `DecimalFormat`.** `aggs::decimal` writes grouping, percent, exponents and half-even rounding.
  Its tests hold what a JVM printed.

## Consequences

- Everything a pipeline reads is rendered first: `bucket_sort` with `size: 10` over 10,000 buckets renders all of them,
  as OpenSearch builds them all.
- `composite` sources on a `boolean` field show `true` and `false`, no longer 1 and 0: `bucket_sort` by `_key` compares
  what the answer shows.
- Divergences:
  - A script outside the subset is a 400 `illegal_argument_exception` when the request is parsed, where OpenSearch runs
    it or answers its `script_exception`. Errors at run time have OpenSearch's types and Edgewit's words.
  - `lang: expression` takes a variable the script does not use, which OpenSearch refuses, and a `bucket_script` of
    `null` gives no value, where OpenSearch does not compile it.
  - A `format` is checked when the request is parsed. An exponent with optional digits before it (`##0.0E0`) and an
    empty format are a 400.
  - The buckets of a keyed answer are a JSON object, whose keys Edgewit writes in order, whatever `bucket_sort` says.
  - A percentile that `percents` does not list is a 400 in a path.
  - `moving_avg` takes a `window` written as a text (`"5"`), as Grafana's data source sends it. OpenSearch refuses it.
  - The `holt` models, `minimize` and `predict` of `moving_avg` stay refused.
