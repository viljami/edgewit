# 0199. `geo_shape` fields, and the queries for shapes

Status: accepted. Spec §4 (mappings, queries).

## Context

OpenSearch indexes a line as segments and an area as triangles (Lucene's `LatLonShape`), in 2^32 steps of longitude and latitude. A
`geo_shape` query compares its own shape with those pieces in one of four relations. Tantivy has nothing for shapes.

## Decision

- **The same pieces as Lucene.** Each place is rounded to the same step. Areas are cut into triangles by clipping ears (the crate
  `earcut`, MIT or Apache 2.0), and each side of a triangle knows whether it is an edge of the area, which `contains` needs. An area whose
  sides cross is a 400: the sides are compared, and then the size of the triangles with that of the area.
- **Two columns' worth of data, no new index structure.** A document's pieces are one text of 7-bit characters in the column store, and
  the box around them is four numbers. A query reads the box of each document, and the pieces only where the boxes meet. A tree of
  boxes can come later behind the same queries.
- **`geo_polygon`, `geo_distance` and `geo_bounding_box` share the code**: the first is an area on a `geo_point` field, the other two
  work on `geo_shape` fields too.
- **`indexed_shape` is read before the search runs**, by a `GET` of the document that goes through users and roles with the caller's own
  headers. So nobody searches with a shape that they may not read, the document may be on any node, and the nodes never send
  each other anything but the shape.
- **A shape goes around the Earth at most ten times.** A line is cut each time that it comes around, so one longitude of 10^12
  would keep a node busy for good.
- **Parameters of the old grid (`tree`, `precision`, `strategy` and three others) are refused.** OpenSearch still takes them and then
  indexes cells of a grid, with coarser answers.

## Checked

Every answer of the compat tests comes from OpenSearch 3.10.1: 61 documents in two formats, 13 shapes in four relations on three
fields, 61 queries with parameters or errors, and 120 generated queries on 150 generated shapes. Before that, 21,000 random queries
on 250 shapes each were run on both. With random places none of 4,400 differed. With places on whole degrees, where shapes touch,
25 of 7,040 did.

## Consequences

- A query reads four numbers of every document that has the field, whatever it finds.
- **Documented divergences:**
  - Two sides that lie on one line but apart from each other don't meet. In Lucene they may, depending on how it cut the area; this
    shows at the antimeridian, where it cuts every area that crosses it.
  - An area whose sides cross is always a 400; OpenSearch indexes some of them.
  - An area can have 100,000 corners, those of its holes included; more is a 400. That is for documents; the shape of a query is not cut. Cutting takes at worst
    the square of the corners: 60,000 in the form of a comb took 4.5 seconds. Several areas in one shape have that work together, so
    a thousand islands of 1,000 corners fit.
  - A longitude beyond 3,600 degrees is a 400. An area more than once around has every longitude.
  - `meta`, `copy_to`, `fields`, `boost` and `similarity` on the field are refused, as is the setting `index.mapping.coerce`. An update
    to `index: false` is accepted, and means nothing.
  - `cardinality`, `geo_bounds` and `docvalue_fields` on the field are refused.
  - `indexed_shape` in the filter of an alias or of a role is refused.
  - A Java error, such as a `null_pointer_exception` for a point where a list belongs, is a sentence, and the causes of an error don't name the
    position in the shape.
  - `_validate` and `_explain` show `geo_shape(field)`.
