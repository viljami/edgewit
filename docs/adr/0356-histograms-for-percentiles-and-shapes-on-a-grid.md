# 0356. Histograms for percentiles, and shapes on a grid

Status: accepted. Spec §5 (aggregations). Amends ADR 0156, ADR 0199 and ADR 0215.

## Context

`percentiles` and `percentile_ranks` take `hdr`, which counts the values in a histogram instead of a t-digest. It was a 400. So were
`geotile_grid`, `geohash_grid` and `geo_bounds` on a `geo_shape` field: maps showed places, but no areas or routes.

## Decision

- **The histogram is our own** (`aggs/hdr.rs`), 130 lines that give the numbers of OpenSearch's HdrHistogram 2.2.2, which is in the
  public domain. A bucket is the first bits of a number's `f64`, so many as `number_of_significant_value_digits` asks for.
- **It keeps only the buckets with values in them.** HdrHistogram has an array for the whole range from the least to the greatest
  value and fails when that gets too wide. Here any two numbers fit in one histogram, and a shard sends only what it counted.
- **Shapes are found by halving.** From the box of a shape down, half a box is dropped when no triangle, line or point of the shape
  reaches it, until the boxes are cells of the grid (`geo/shape/cells.rs`). The shape comes from its column, not from `_source`.
- **The key of a bucket finds its shapes again**, so `top_hits` inside works: the query looks for shapes that reach the cell.
- **`geo_bounds` takes the corners of the box of each shape** as if they were places.
- **What OpenSearch refuses on shapes stays refused**: `geohex_grid`, `geo_centroid`, `geo_distance` and `geotile_grid` in a
  `composite`, with its errors.

## Checked

38 aggregations with `hdr` and 43 on shapes, errors whole. OpenSearch and Edgewit are asked the same lists by the compat tests, and
Edgewit's own tests read them too.

## Consequences

- Divergences: a negative value with `hdr` is a 400 that names it, where OpenSearch answers with a 500. Values too far apart for
  HdrHistogram, and a negative number in the `values` of `percentile_ranks`, have a result; OpenSearch answers with a 500.
- Nodes send each other one new kind of partial result. A node of an older release refuses these aggregations in a rolling upgrade.
