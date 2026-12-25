# 0263. Tiles of a map in a `composite`

Status: accepted. Spec §5. Amends ADR 0035 and ADR 0215.

## Context

`geotile_grid` is the fourth kind of source that a `composite` takes in OpenSearch, and the only one that Edgewit refused. A `geotile_grid` of its own shows at most `size` tiles, so a map with more of
them can only be read in pages: by a `composite`, as a transform or an export does.

## Decision

- **The source is the aggregation of ADR 0215**, one link of the chain of ADR 0035: the same tiles, `precision` and `bounds`. As a source it shows every tile, not the 10,000 with the most places.
- **Tiles order by zoom, column and row**, as numbers. `after` takes a tile (`"7/72/36"`), which need not hold a place or be on the map, or its number, as in OpenSearch.
- **`missing_bucket` and `missing_order`** work as for the other sources (ADR 0244).
- `size` and `shard_size` are refused: a source has none. `geohash_grid` is not a source in OpenSearch either.

## Consequences

- Nothing changes on disk or between nodes.
- A document with two places in one tile counts once there. OpenSearch counts it twice in a `composite`, and once in a `geotile_grid` of its own.
- The error for `geotile_grid` with something other than an object is that of the other sources, which differs from OpenSearch's.
