# 0367: Stored fields

- Date: 2026-12-27

## Context

A field with `store: true` is kept beside `_source` in OpenSearch, and `stored_fields` shows it. Edgewit accepted both and
showed nothing, so an application that reads `hits.hits[].fields` got hits without the field.

## Decision

- **The values come from the document that Edgewit keeps anyway** (ADR 0365), so `store: true` takes no disk, and every
  index has its stored fields, those created earlier included.
- **They show as OpenSearch 3.10.1 keeps them**: in the order of the document with doubles, after `ignore_above`,
  `null_value`, `normalizer` and `copy_to`; dates in the field's format; a point as `"lat, lon"`; a range as Java's text of
  it, such as `[1 : 5)`. `wildcard`, `completion`, shapes and rank features take `store` and keep nothing.
- **Searches, inner hits and `top_hits` take patterns and aliases.** `GET /{index}/_doc/{id}`, `_mget` and `_explain` take a
  field's own name alone. A name of an object is a 400.
- With `docvalue_fields` the values of a field follow the stored ones; `fields` replaces both.
- **`_none_`** also leaves out `_routing`, and is refused beside `_source` or `fields`, with OpenSearch's error.
- `_explain` takes `_source`, `_source_includes`, `_source_excludes` and `stored_fields`, and shows the document under `get`.
- Roles count as for `_source`: a hidden field shows nothing, a masked one its mask.

## Consequences

- Requests that named an object, or combined `_none_` with `_source` or `fields`, answered before and are refused now.
  That is a breaking change.
- Values that several fields copy to one come in the order of the fields' names, where OpenSearch has the order in which
  the document gives them.
