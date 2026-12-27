# 0298. `xy_point` and `xy_shape`: places on a flat map

Status: accepted. Spec §4 (mappings, queries).

## Context

OpenSearch's geospatial plugin has two field types for places that are not on the Earth: a floor plan, a game board, a chip. Their
coordinates are any numbers with the digits of a `float`, and the `xy_shape` query compares them as Lucene's `XYShape` does, on a flat
map. Edgewit cuts `geo_shape` values into points, segments and triangles (ADR 0199), whose corners are whole steps of degrees.

## Decision

- **One code for both maps.** A `Surface` says whether a step stands for degrees or for the bits of a `float`, put in the order of
  the numbers. The text in the column store, the box around a document's shapes, the scan and the four relations stay the same.
- **Areas are cut on a grid of their own.** The bits of a `float` are no scale: a straight line would bend. So an area is laid on
  2^32 whole steps from side to side, each a power of two, cut there, and every corner then gets its own numbers back.
- **An `xy_point` is indexed as a shape of points**, and searched by the same scan. There is one form on disk to read, and a
  document with several points needs nothing more.
- **Points take `intersects` only, and areas only**, as in the plugin: a box, a polygon, several, a circle, or a collection, of which
  every shape must have a point of the document.
- **The radius of a circle is read as a distance**, as in OpenSearch: `5` and `5m` are 5 units of the map, `1km` is 1,000.
- **A field with `ignore_malformed` keeps the points behind a bad one** and drops those before it, as OpenSearch does. That was missing
  for `geo_point` too, and now holds for both.

## Checked

391 answers of OpenSearch 3.10.1 are in one list, `xy.json`, which the compat tests ask both servers and Edgewit's own tests read:
66 mappings, 22 updates of one, 125 documents and 178 searches, their errors whole. Random shapes were compared besides, as told below.

## Consequences

- An index made by an older release has neither field, so nothing changes on disk for one.
- A query reads four numbers of every document that has the field.
- **Documented divergences:**
  - Those of `geo_shape` about sides that lie on one line apart from each other, and about areas whose sides cross, some of
    which OpenSearch indexes.
  - `MULTIPOINT EMPTY` and other empty texts but `POINT EMPTY` are refused; OpenSearch keeps a document without a place.
  - `exists` on an `xy_shape` with `doc_values: true` finds the documents; OpenSearch fails.
  - A `null` for `ignore_malformed` or `ignore_z_value` is refused in a sentence; OpenSearch shows a `null_pointer_exception`.
  - `[1]`, which ends too early, is refused as no point; OpenSearch shows an error of its JSON parser.
