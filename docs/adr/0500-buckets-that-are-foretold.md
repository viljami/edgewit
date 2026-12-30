# 0500: Buckets that are foretold

- Date: 2026-12-30
- Extends: [ADR 0148](0148-pipelines-over-the-answer.md), which refused the `holt` models, `minimize` and `predict` of `moving_avg`

## Context

Of the aggregations of OpenSearch, only these parts of `moving_avg` were missing. The formulas exist already: `MovingFunctions` of Painless has them for `moving_fn` (ADR 0489).

## Decision

- **One place for the formulas:** `moving` in `edgewit-painless` gives a forecast of any length. `moving_fn` takes its first number.
- **Predicted buckets follow the last bucket with a value,** as in OpenSearch: they fill the empty ones that are there, and new ones come after those. Their keys take the interval, offset and
  time zone of the histogram, so a pipeline knows how its parent shows keys (`Plan`). In a cluster, the node that was asked adds them after the reduction.
- **`minimize` is the simulated annealing of OpenSearch** with the same heat, steps and cost, and a fixed seed.
- **The buckets of a keyed histogram say their place** until the pipelines have run. The JSON object they are in sorts by text, so `100.0` came before `20.0` and `derivative`, `cumulative_sum` and
  the moving functions gave wrong numbers.

## Differences that stay

- `minimize` gives the same numbers each time. Those of OpenSearch change from one request to the next.
- A `predict` that would lead to more than `search.max_buckets` buckets is a `too_many_buckets_exception`. OpenSearch makes them all, up to 2,147,483,647.
- `"buckets_path": []` is a 400. OpenSearch answers with a 500.
- A number that does not fit an integer is refused without the "at [Source: …]" of Java's reader.
- `min_bucket` and `max_bucket` list tied `keys` of a keyed histogram by text if no pipeline is inside the histogram.

## Consequences

- No aggregation of OpenSearch's core is refused by name any more.
- Numbers of pipelines over keyed histograms change where the keys sort differently as texts.
