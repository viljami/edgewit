# 0440: Maps are uploaded as GeoJSON

- Date: 2026-12-27
- Changes: [ADR 0299](0299-hexagons-and-features-of-a-map.md)

## Context

Dashboards draws region maps from an index with one shape per document, and fills that index with
`_plugins/geospatial/geojson/_upload`. Edgewit had the processor `geojson-feature`, but the upload was an unknown path, so
a map had to be cut into features and sent with `_bulk`.

## Decision

- **An upload is a `_bulk` of the caller.** The features run through `geojson-feature` in memory, then go to the index with
  the rights of who uploads. `POST` wants a new index, `PUT` also takes one that is there. The answer comes when a search finds
  the documents.
- **Rights are those of OpenSearch:** `cluster:admin/upload_geojson_action`, and storing and deleting pipelines, besides those
  of the index.
- **The limits are OpenSearch's:** 10,000 features, and the four settings
  `plugins.geospatial.geojson.max_{coordinates_per_geo,holes_per_polygon,multi_geometries,geometry_collection_nested_depth}`.
- **`_plugins/geospatial/_upload/stats` adds up all nodes** of a cluster, since each began.
- **Statuses are kept, odd ones too.** Missing `data`, or no feature in it, is OpenSearch's 500.

## Differences that stay

- OpenSearch stores a pipeline for each upload and deletes it afterwards. Edgewit stores none, so none is left behind when
  an upload fails.
- An upload that is refused makes no index. OpenSearch leaves an empty one when `data` has no feature.
- `metrics` lists the latest 1000 uploads of each node. OpenSearch lists all of them, for as long as its memory lasts. The totals
  count all.
- A body that is a list is a `parse_exception` instead of a `not_x_content_exception`. Both are a 400.

## Consequences

- An upload is one request in memory, so `limits.max_body_bytes` limits the size of a map.
