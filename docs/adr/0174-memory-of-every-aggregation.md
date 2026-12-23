# 0174. What every aggregation keeps counts, and CI has limits

Status: accepted. Spec C4, §8a. Completes ADR 0103 (the memory limit of searches).

## Context

ADR 0103 counts what a search keeps, by estimates. A test of all 420 pairs of one aggregation in another, over 100,000
documents with values of their own in every field, killed a node with 512 MB in 28 cases, each with a single search. The
counts had four gaps:

- the lists of buckets in `range`, `filters` and the aggregations with one bucket, and the boxes of `geo_bounds`,
- the first bucket of a `terms`, for which its index makes room for eleven keys,
- what a metric shows inside its own result, such as 99 percentiles,
- everything collected on `nested` objects: when the objects of a block were let go of, their count was given back, and
  with it all that the block had added to the buckets.

A block of 1024 documents could also go far past the limit before the next check.

## Decision

- **All of these count.** Objects held for a while are now counted apart from the search around them
  (`Charge::keep`).
- **Past the limit nothing more is made.** Collecting, merging and new lists of buckets stop at once; the search fails at
  its next check, as before.
- **A test in CI runs every pair** with four clients at once, on nodes with 512 MB and 1 GB: each search gets a result or
  one of OpenSearch's refusals, and the node stays up.
- **CI has limits for memory and time,** in `crates/edgewit-e2e/tests/edgewit/budgets.rs`: 32 MB at rest, 160 MB with
  200,000 log lines loaded, and 50 ms for the median of five common searches. A run needs 12 MB, 45 MB and under 5 ms. The
  distance is wide because CI machines are shared and differ: the limits catch a regression, the benchmark shows a trend.
  The size of the image has its own gate (spec C3).

## Consequences

- Searches that were near the limit may now be refused, because more of what they keep counts.
- The counts stay estimates. The test, not the estimate, is what shows that a node survives.
- A new aggregation belongs into the list of the test.
