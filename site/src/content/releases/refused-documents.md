---
version: 12.0.0
---

A refused document says why its value does not fit, in `caused_by`. A `geo_point` takes an altitude, and a geohash is the south-west
corner of its cell. **Breaking:** geohashes in capital letters and a `null` among points are refused, as in OpenSearch. To move
points that were written as geohashes, run `_update_by_query`
