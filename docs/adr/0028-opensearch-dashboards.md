# 0028. What OpenSearch Dashboards needs

Status: accepted. Spec §4 (mappings, settings), §5 (OpenSearch Dashboards), §9 M12 to M14. Builds on ADRs 0011,
0026 and 0027.

## Context

Milestones M12 to M14 are OpenSearch Dashboards 3.10 working against Edgewit: it starts and migrates its
saved-objects index, Discover lists and filters documents, and visualizations and dashboards render. Running a real
Dashboards against Edgewit behind a logging proxy, and opening each app in a browser, showed every request it sends
that Edgewit refused. In order: `filter_path` on `_nodes`, `_cat/templates` and `_cat/plugins`, the saved-objects
mapping (`dynamic` and `enabled` on objects, `nested`, `index`, `doc_values`, `ignore_above`, `_meta`) and its
`auto_expand_replicas` setting; then `rest_total_hits_as_int`, `simple_query_string`, `match_phrase_prefix`,
`_update` with `_source_includes` and the `_source` URL parameter for saved objects; then Discover's `highlight`,
`stored_fields`, `script_fields`, `version`, `timeout`, `time_zone` on `date_histogram` and `constant_score`; then
`nested` for references, `top_hits` with `docvalue_fields`, `ignore_throttled`, aggregation `meta` and `_value`
scripts for Timeline; and `_resolve/index`, `GET /_mapping`, `GET /_aliases` and `GET /_template` for the index
pattern wizard and the console. Scroll and point in time, which the milestone table guessed, are not used.

## Decision

- **Store `nested` as an object.** The saved-objects index maps `references` as `nested`, and Dashboards queries it
  with `nested` for one reference's id and type together. A real nested field is a hidden document per object, a
  second kind of document in every shard, collector and count. Edgewit keeps the field an object and runs a
  `nested` query on the whole document. A reference query can then match an id of one reference and a type of
  another; for saved objects that never happens in practice, and the divergence is documented.
- **Keep mapping options that change nothing visible.** `index`, `doc_values`, `store`, `norms` and `ignore_above`
  are kept in `mapping::options` and shown as given, so a mapping round-trips and Dashboards' migration hashes
  match, but every field is still indexed. Refusing them would block Dashboards; honoring them would need a second
  storage path for a saving no Edgewit user asked for. `dynamic` per object and `enabled: false` are honored:
  `mapping::dynamic` and `document` walk paths and stop at a disabled object.
- **Highlight from `_source`.** `search::highlight` takes the terms each positive query clause looks for
  (`highlight::terms`) and marks whole words of the hit's `_source` values, the way the default `unified`
  highlighter marks a standard-analyzed field. It needs no stored offsets or term vectors, so indexing stays as it
  is. Fragments are cut at word boundaries, not sentences.
- **`filter_path` as a layer.** `crates/edgewit::filter_path` reads the parameter, removes it from the URI and
  filters the JSON answer of every route, so no handler needs to know about it.
- **Small compatibility shims, each where its request lands.** `simple_query_string` rewrites into the existing
  `query_string`; `match_phrase_prefix` expands its last term from the term dictionary; `constant_score` wraps the
  compiled filter; `aggs::meta` copies each aggregation's `meta` into its result after deferred aggregations ran;
  `aggs::zone` resolves `time_zone` (offsets and IANA names through `jiff`) for `date_histogram` bucketing and
  key rendering.

## Consequences

- A `nested` query can match where OpenSearch's would not, when two clauses hit different objects of one document.
- `index: false` fields stay searchable; OpenSearch refuses a search on a field with neither index nor doc values.
- Highlighting re-reads `_source` for each hit, and fragments differ from OpenSearch's on long values split into
  several fragments; Discover asks for whole values (`fragment_size` 2147483647), which match.
- `jiff` (no default features, with its bundled time zone database) enters `edgewit-core` for IANA time zones. `chrono` and `chrono-tz` were tried first but are flagged unmaintained (RUSTSEC-2026-0543, RUSTSEC-2026-0555).
- The test that proves M12 to M14 starts a real Dashboards in Docker in the image job
  (`crates/edgewit-e2e/tests/dashboards`), next to the Grafana one, so a Dashboards upgrade that sends something new
  fails there first.
