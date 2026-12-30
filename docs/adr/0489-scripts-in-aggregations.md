# 0489: Scripts in aggregations

- Date: 2026-12-30
- Changes: [ADR 0148](0148-pipeline-aggregations.md), whose `bucket_script`, `bucket_selector` and `moving_fn` had a small language of their own, the script of `script_heuristic` likewise, and
  [ADR 0488](0488-scripts-in-searches.md), whose list of contexts had no aggregations

## Context

Painless ran in updates, copies, pipelines and searches. An aggregation with a `script` was a 400, `scripted_metric` was unknown, and the scripts over buckets took expressions
over `params`, with `if` and `return`: no variables, loops, lists or `holtWinters`.

## Decision

- **An aggregation takes a `script`** (context `aggs`) alone or beside its `field`. Alone, the script gives the values of a document: one, a list, a set or an array. Beside a field it
  runs once for each value, which it reads as `_value`. `weighted_avg`, `multi_terms`, `composite` and `top_hits`' sources take one too, as do `ranges`, histograms and
  every metric that OpenSearch gives a `script`.
- **`value_type`** says what the values of a script are. Without it they are texts or numbers by the aggregation, as in OpenSearch.
- **`scripted_metric`** has its four scripts (`aggs_init`, `aggs_map`, `aggs_combine`, `aggs_reduce`). Each bucket of a shard has a state, which lives until the shard's
  documents are in. What `combine_script` gives travels to the node that answers as a value of its own form, which keeps the types of Java that a later script can tell
  apart: `int` from `long`, a `HashMap` from a `TreeMap`, dates.
- **`bucket_script`, `bucket_selector`, `moving_fn` and `script_heuristic` run Painless** (`bucket_aggregation`, `aggregation_selector`, `moving-function`, `script_heuristic`), with all of
  `MovingFunctions`. The counts of a heuristic divide as whole numbers, like OpenSearch's.
- **`lang: expression` stays for `bucket_script` and `bucket_selector`**, as Edgewit's own small reader. The conditions of monitors use the same one.
- **What a failing script answers is OpenSearch's**: a failed shard while documents are collected, a `search_phase_execution_exception` without shards once buckets are put together. A stored
  script that is missing is a 404 in both.
- **A state counts as memory.** A state is weighed as it grows, 5 KB at least as in OpenSearch, and the circuit breaker of requests (ADR 0457) ends a search whose states take too
  much. A value that travels may have 500 levels.
- **A search looks at its `timeout` after every run of a script**, here and in queries, scores and sorts. It looked once in about 1000 documents before, for which a script may take
  hours.
- **The coordinating node has the stored scripts at hand** for what it puts together, wherever the shards are.

## Users who may not see everything

As in ADR 0488: scripts run on documents that were found, so never on one that a role hides; `doc` has no hidden fields; a user with masked fields gets a 403.

## Differences that stay

- `expression` scripts of the other aggregations are refused until the next milestone.
- A `composite` source counts a document once for each bucket. OpenSearch counts it once for each value, also when two values fall into one bucket.
- `significant_terms` and a composite `terms` source without a field and a script are a 400 that says so, instead of a 500.
- An unknown `value_type` is refused by its name, also where OpenSearch says `[userValueTypeHint] must not be null`.
- A `BigInteger` over 64 bits prints as a double.
- `auto_date_histogram` reduces once. OpenSearch may run the scripts of its sub-aggregations again when it widens the intervals.
- A `nested` aggregation of a user whose roles hide fields refuses scripts, since the objects are then read from `_source`.
- Names of classes in errors are those of Painless, `boolean[]` for `[Z`.
- `ChronoField.range()` is not there.

## Not chosen

- **Sending the state of a shard as JSON**: a `reduce_script` would see an `int` where the shard had a `long`, and a text where it had a date.
