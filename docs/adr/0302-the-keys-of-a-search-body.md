# 0302. The keys of a search body

Status: accepted. Spec §5 (search). Follows ADR 0104 and 0250.

## Context

ADR 0250 made queries strict and left out the keys of the search body itself. Of 148 bodies with values that do not fit
`size`, `track_total_hits`, `version` and the other keys, Edgewit answered 46 differently from OpenSearch 3.10.1: it refused
`"size": 1.5` and `"track_total_hits": "true"`, which OpenSearch reads, and took `"version": "x"` for `false`.

## Decision

- **One reader for numbers and flags** (`search::given`), which does what OpenSearch's JSON parser does: a number may be a
  text, loses its fraction and must fit an `int`; a flag may be `"true"`, `"false"` or an empty text. Queries use it too.
- **Errors in OpenSearch's words**, whole, with their places. A key is refused where it stands, so the first mistake in the body is
  the one that is told.
- **`ext`, `derived` and `verbose_pipeline`** are known. An empty `ext` or `derived` and `"verbose_pipeline": false` ask for nothing.
  Anything more is a 400: a section of `ext` belongs to a plugin, of which Edgewit has `rerank` (ADR 0343) and `ml_inference`, and derived fields are scripts.
- **`include_unmapped` in an item of `fields` is refused.** Clients of Elasticsearch send it, and Edgewit took it without effect.
  OpenSearch does not know it.
- **`search_after` with a search that is ordered by the best score alone is refused:** hits with the same score would be skipped
  or shown twice. OpenSearch calls it a sort without fields.
- **A list, an object or `null` where a query takes one value is refused before the query is read** (`query/shape.rs`), as OpenSearch's
  parsers look at the kind of a value before its name. Of 883 queries with such values, 639 had got another answer or place.
- **A field without a name is refused.** `{"term": {"": "x"}}` found nothing; it is mostly a variable that was not filled in.
- **`_mget` reads the names of its documents the same way:** a number is a text, a list gives its last value, `null` is none, and every
  missing name is told, not the first alone. In a cluster a document whose `_id` is a number is asked of the shard that holds it.
  Before, one such id sent the whole request to one node, which missed the documents of the others.
- **The actions of `POST /_aliases` are read by one reader** (`alias/entry.rs`), which the `alias` action of index policies needs too:
  71 bodies give OpenSearch's answers, whole. `alias` beside `aliases` is refused, a flag may be a text.
- **Major version**, as bodies that got an answer are now a 400.

## Checked

393 bodies, 912 queries and 71 bodies of alias actions with their answers, asked of both servers by the compat tests and read by Edgewit's own.

## Consequences

- Nothing changes on disk or between nodes.
- **Documented divergences.** `track_total_hits` below -1 is a 400 in the words that OpenSearch has for the parameter in the URL;
  in the body it fails while the shards' answers are joined. An empty `collapse` is a 400, where OpenSearch fails with a
  `null_pointer_exception`, and an empty `slice` is an error, where OpenSearch answers without a hit.
- In queries: a negative `boost` names the query, where OpenSearch prints the whole of it; `null` or a list for `boost`, `score_mode`
  or `ignore_unmapped` of `nested` is a 400, where OpenSearch passes over it; a negative `phrase_slop` is a 400 in every
  `query_string`, not only in one with a phrase on a named field; `{}` as the end of a `range` is an invalid bound.
