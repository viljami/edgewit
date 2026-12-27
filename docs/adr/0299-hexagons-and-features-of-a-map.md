# 0299. Hexagons and features of a map

Status: accepted. Spec §4 (ingest pipelines) and §5 (aggregations). Amends ADR 0215.

## Context

Three parts of OpenSearch's geospatial plugin were left after the flat map of ADR 0298: the aggregation `geohex_grid`, the ingest
processor `geojson-feature`, and `ip2geo` with its data sources. Maps in OpenSearch Dashboards count places in hexagons, and map
tools write GeoJSON features.

## Decision

- **`geohex_grid` is a third grid of ADR 0215.** A cell is a number there, and the buckets, `size`, `bounds` and the order of equal
  counts are the same code. The number of a hexagon is its H3 index, so buckets with as many places come in OpenSearch's order.
- **The hexagons come from the crate `h3o`** (BSD-3-Clause, no unsafe code reached by us, no C), a port of Uber's H3. Writing H3
  ourselves would copy its tables of 122 base cells and their rotations for no gain.
- **`geojson-feature` sets the properties in the order of a Java map**: when one is called
  `a` and another `a.b`, the order decides what stays.
- **`ip2geo` stays refused.** It downloads its data from the network on a schedule. `geoip` finds places with files that the operator
  brings (ADR 0154).
- **The upload of a whole `FeatureCollection`** (`_plugins/geospatial/geojson/_upload`), which Dashboards uses, is not there; `_bulk`
  with the processor does the same.

## Checked

158 places, eight of them at the pentagons between the hexagons, in all 16 resolutions; 33 aggregations and 46 features, their
errors whole. Each list is asked of OpenSearch and Edgewit by the compat tests, and read by Edgewit's own.

## Consequences

- Nothing changes on disk. In a cluster, upgrade every node first: an older one refuses `geohex_grid`.
- `shard_size` has no effect, as for the other grids: Edgewit counts every cell.
- **Documented divergence:** a pipeline such as `bucket_sort` inside a `geohex_grid` works. OpenSearch 3.10.1 forgets what it did
  and shows every bucket; it works there under the other two grids.
