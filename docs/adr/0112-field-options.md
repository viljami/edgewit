# 0112. `ignore_above`, `index: false` and `doc_values: false` are followed

Status: accepted. Spec §3 (search, aggregations), §4 (mappings). Replaces the part of ADR 0028 that kept these parameters
without effect.

## Context

Edgewit kept and showed `ignore_above`, `index` and `doc_values`, and indexed every value anyway. So the same request
gave another answer than OpenSearch: a `term` on a 300-character `keyword` found a document OpenSearch does not find, a
`terms` aggregation had buckets OpenSearch does not have, and a search on a field that cannot be searched answered hits
where OpenSearch answers an error. Every string mapped dynamically has `ignore_above: 256`, so this concerned most
indices.

## Decision

Measured on OpenSearch 3.10.1:

- **`ignore_above`:** a `keyword` value longer than it (as Java counts: an emoji is two characters) is not indexed and
  has no doc value. It stays in `_source`, and `fields` and `docvalue_fields` leave it out. In an array only the values
  that are too long are left out. The limit may change; it then holds for documents written after.
- **`index: false` with doc values,** the default for every type but `text`: the field is still searched, through its doc
  values, and every match scores the same. OpenSearch 3 does this, though its documentation says that such a field
  cannot be searched. `_field_caps` calls it not searchable.
- **Neither index nor doc values,** or a `text` field with `index: false`: queries that look for a value get OpenSearch's
  `query_shard_exception` ("Cannot search on field [f] since ..."); `exists`, and lenient queries such as a
  `query_string` over every field, find nothing.
- **`doc_values: false`:** sorts, aggregations and `docvalue_fields` get "Can't load fielddata on [f] ...", `collapse` and
  `slice` their own errors.
- **`index` and `doc_values` are fixed** once a field is mapped, with OpenSearch's error for a mapping update that would
  change them.
- **Existing indices keep the old behavior until they are reindexed.** Their documents were indexed whole, so
  following the parameters halfway would split an index into documents that are found and documents that are not. The
  mappings of a new index carry a flag (`follows_options`), which a catalog from an older release does not have. No
  segment is rewritten on upgrade, and the layout of the index files does not change.

## Consequences

- An index created after the upgrade, by a request, a rollover, a reindex, a restored snapshot or a follower, answers as
  OpenSearch does. A search for a string of more than 256 characters on a dynamic `keyword` subfield no longer finds it
  there; map the field with a higher `ignore_above`, or none, to keep it.
- A `text` field with `index: false` takes no space in the index, and neither does a `keyword`, `ip` or `geo_point`
  field without an index and doc values. Writing such large keywords as terms made the next commit slow: 2,000 values of
  10 KB took 2.7 s, and take 0.02 s without. Numbers, dates and booleans keep their columns: Edgewit reads them itself,
  for data retention for example.
- A `keyword` with `index: false` alone still writes its terms next to its column (issue #428).
- **Documented divergences:** `store` and `norms` still change nothing. `ignore_above` on a type other than `keyword` is
  accepted, where OpenSearch refuses the parameter, so that snapshots of such indices can still be restored. When a
  query over several fields meets more than one that cannot be searched, OpenSearch names one in hash order, Edgewit
  the first by name.
