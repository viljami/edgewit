# 0020. `cardinality` is exact up to its `precision_threshold`, then a fixed-size sketch

Status: accepted. Spec §5 (aggregations). Supersedes the "`cardinality` is exact" divergence of ADR 0009.

## Context

ADR 0009 made `cardinality` exact: a set of every distinct value. That costs memory per distinct value, per bucket,
so a `cardinality` of request or user ids, or one under a `terms` or `date_histogram` with many buckets, could take
far more memory than a small device has. OpenSearch bounds that memory with `precision_threshold`: it counts
(almost) exactly up to the threshold and estimates with HyperLogLog++ past it, in `2^p` bytes per bucket.
Exactness past the threshold is rarely needed; bounded memory always is on an edge device.

## Decision

- **`precision_threshold` as in OpenSearch.** Default 3000, negative refused. The sketch precision `p` is
  OpenSearch's `precisionFromThreshold`: the bits a hash table of `threshold / 0.75` four-byte entries needs, from 4
  to 18 (14 by default, so 16 KiB per bucket; 256 KiB at most).
- **Exact up to OpenSearch's switch point.** Distinct values are kept in a set while there are at most
  `2^p / 4 * 0.75` of them (3072 by default), OpenSearch's linear-counting limit. OpenSearch counts 32-bit hashes
  there, Edgewit the values, so Edgewit is exact where OpenSearch is almost exact, and they agree on real data.
- **A HyperLogLog sketch past it.** The set is replayed into `2^p` one-byte registers, using OpenSearch's hashes
  (murmur3 x64 128 of a keyword's bytes, `mix64` of a number's bits). Shards and segments merge by register
  maximum, so the result does not depend on how the data is split.
- **Ertl's improved estimator** (<https://arxiv.org/abs/1702.01284>) instead of HyperLogLog++'s empirical bias
  tables: no 5000 lines of constants, and the same accuracy, about `1.04 / sqrt(2^p)` (0.8% by default).

## Divergences

- Past the switch point the estimate is not OpenSearch's number: both are within the same error of the true count,
  but they correct the raw estimate differently. Compat tests check estimates against their error bound, not a
  snapshot (`compat/cardinality.rs`).

## Consequences

- Memory per `cardinality` state is bounded: at most the switch point's values, then `2^p` bytes.
- `terms` counts stay exact (ADR 0009); only `cardinality` estimates, and only past its threshold.
- A client that needs an exact count of more distinct values raises `precision_threshold`, up to OpenSearch's
  maximum precision (exact up to 49 152 values).
