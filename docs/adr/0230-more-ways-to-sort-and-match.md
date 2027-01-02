# 0230. Sorting by distance and by objects, `terms_set`, and `collate`

Status: accepted. Spec §4 (search).

## Context

Four parts of the search body were refused with a 400: `_geo_distance` and `nested` in `sort`, the query `terms_set`, and `collate` in the
`phrase` suggester. Shops use the first two together: the nearest branch, the cheapest offer that is in stock.

## Decision

- **`_geo_distance`** measures from one or several points to those of a `geo_point` field, on the globe (`arc`) or on a plane. The points are
  read from the field's column at Lucene's precision. A document without a place is infinitely far, in either order.
- **`nested`** names the objects whose values count: `path`, `filter`, `max_children`, and `nested` for objects in objects. The older
  `nested_path` and `nested_filter` do the same.
  - The sort values of all documents that may match are made before the first is collected, and held in memory that the request breaker counts.
  - They come from columns when those tell which value is which object's (ADR 0219), and from the objects in `_source` when not. Without
    `filter` and `max_children` the document's own column has all the values already.
- **`terms_set`** finds documents that have at least as many of the terms as a field of theirs says (`minimum_should_match_field`), or as a
  script computes. The script is of the Painless subset that pipeline aggregations take (ADR 0220), with `doc` and `params.num_terms`.
- **`collate`** fills a search template with each correction and asks every shard whether a document matches. Corrections that find nothing are
  left out, or marked `collate_match: false` with `prune: true`.
- **Masked fields** (ADR 0040): a sort by the distance to a masked field is refused, as other sorts on one are.

No format on disk or between nodes changes.

## Checked

Sixteen compat tests on OpenSearch 3.10.1 and on Edgewit, a cluster of three nodes, and 400 random searches sorted by objects, sent to both
servers: the same documents, order and sort values in all.

## Consequences

- One new dependency, `libm`, whose `sin`, `cos` and `asin` give the same distance on every machine.
- **Documented divergences of `sort`:**
  - A field of objects sorted without `nested` uses the values of all the objects. In OpenSearch every document is missing them (until ADR 0241).
  - A `filter` runs on the objects at `path` alone. OpenSearch also runs one like `match_all` on the objects inside them.
  - `_geo_distance` on a field that is no `geo_point` is a 400 (OpenSearch: 500), as is a field that one of several indices lacks,
    unless `ignore_unmapped` is on. On an `alias` it measures; OpenSearch finds no place.
  - `distance_type: plane` may differ in the last digit.
- **Documented divergences of `terms_set`:**
  - A script outside of the subset is a 400, and a stored one that is missing a 404 (OpenSearch: 400).
  - `_explain` of a document with too few of the terms says so without counting them.
- **Documented divergences of `collate`:** a query in another `lang` than `mustache` and a stored template (`id`) are refused with a 400. (Stored templates work since ADR 0507.)
