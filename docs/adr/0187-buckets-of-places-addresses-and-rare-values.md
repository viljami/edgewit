# 0187. Buckets of places, addresses, rare values and shared filters

- Status: Accepted
- Date: 2026-12-23

## Context

`ip_range`, `geo_distance`, `geohash_grid`, `geotile_grid`, `rare_terms` and `adjacency_matrix` were a 400 in Edgewit.
OpenSearch Dashboards sends the grids for its maps. The aggregation engine (ADR 0009) puts values into buckets by a
number, a text or a range, and none of the six needs more than that.

## Decision

- **A point becomes a number before it gets a bucket.** `geo_distance` turns it into its distance, so its rings are
  ranges. A grid turns it into the number of its cell, the one OpenSearch orders its buckets by, so its cells are the
  keys of a `terms`. What nodes send each other stays as it was.
- **Points are rounded as Lucene's doc values are** before they are measured, so a place on an edge falls on the same side
  as in OpenSearch.
- **`rare_terms` counts every value.** OpenSearch keeps a cuckoo filter of the values it has dropped, which may take a
  rare value for a common one. `precision` is checked and has no effect. `max_doc_count` limits what is shown, not what
  is counted, so a field with many values takes the memory of a `terms`, within the request breaker.
- **`adjacency_matrix` runs its filters as `filter` does**, block by block beside the search's own query, and counts each
  pair that shares a document. `index.max_adjacency_matrix_filters` (100) limits them.
- **`top_hits` inside these buckets is a search with the bucket as a query** (ADR 0017). For cells and rings that is
  `_geo_bucket`, a query of Edgewit's own that other nodes parse. OpenSearch has no query that means the same.
- **A bucket that holds the `missing` value finds the documents without one too.** `top_hits` left them out before, in
  `terms` and the histograms as well.

- **A segment's addresses and places are read once.** Their columns hold texts. The bounds of an `ip_range` become the
  ordinals between which its addresses are. The points are all read at once when an aggregation has asked for one in
  64, into 8 bytes each, for the time of the search. `geo_bounds` and `geo_centroid` read them so too.

## A geohash is a corner

A geohash as a point (`"at": "ud9wr"`) stands for the south-west corner of its cell in OpenSearch. Edgewit took the
middle, up to 2.4 km away for five letters. It takes the corner now, in documents that are already indexed too, because
points are read from the text of the document. As a corner of a box, a geohash stands for that corner of its cell.

## Divergences

- `rare_terms` is exact, so it may show a value that OpenSearch misses.
- The grids count every cell, so `shard_size` has no effect. With several shards OpenSearch may miss a cell, or count
  too few documents in one.
- `bounds` of a grid with a missing side is no box, as in OpenSearch.
- `caused_by` is one level deep in the error of a shard.

## Consequences

- The median of nine searches over 200,000 documents on one shard, in milliseconds, on the same shared 4-core machine:

  | Aggregation | OpenSearch 3.10.1 | Edgewit |
  |---|---|---|
  | `ip_range`, two ranges | 10 | 11 |
  | `adjacency_matrix`, ten filters | 28 | 25 |
  | `rare_terms`, 110,000 different values | 467 | 336 |
  | `geo_distance`, three rings | 32 | 55 |
  | `geohash_grid` | 21 | 87 |
  | `geotile_grid` | 20 | 73 |

- The grids stay slower because Edgewit keeps a point as a text and reads it back, where OpenSearch keeps a number. A
  numeric column would change the format on disk.
- `terms` over 110,000 different values went from 996 ms to 311 ms, because the texts are now read in one pass.
