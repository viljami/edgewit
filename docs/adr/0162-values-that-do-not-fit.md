# 0162. A document may keep what fits when a value does not

Status: accepted. Spec §4 (field types, metadata fields). Builds on ADR 0112 (what a field keeps out of the index).

## Context

One bad value, such as `"n/a"` in a `long`, refuses the whole document. OpenSearch's `ignore_malformed` skips the value and
indexes the rest, and names the field in the metadata field `_ignored`. Edgewit refused the parameter and the setting. It also
took a document that gives a metadata field, such as `_id`, a value, which OpenSearch refuses. With `_ignored` in every hit,
such a document could contradict its own metadata.

## Decision

- **`mapping::malformed` answers one question for a path:** does this field skip what does not fit? The field's parameter
  goes before `index.mapping.ignore_malformed`. The document check, the values that are indexed and `_ignored` all ask it.
- **One walk finds the values and the fields that skipped some** (`fields::Found`). `_ignored` is indexed as a keyword
  under a reserved name, as `_routing` is, so queries need no code of their own.
- **`_ignored` is what was skipped when the document was indexed,** read from the index's column. For a document that is
  not refreshed yet, it is worked out from `_source` with the same walk.
- **Names come in the order of a Java `HashSet`** (`java_hash`), which is how OpenSearch lists them.
- **OpenSearch's silences are kept.** An object in place of a number, and what `keyword`, `text` and `boolean` skip under the
  setting, are in no `_ignored`.
- **A skipped point takes the field's other points with it,** and a point with a latitude over 90 is brought into range, both as in
  OpenSearch.
- **The ten metadata names are refused at the root** of a document and of a mapping (`fields::is_reserved`), whatever
  `dynamic` says. An index that skips what does not fit keeps such a document, as OpenSearch does.

## Consequences

- Refusing metadata names is a breaking change, hence a major version. Nothing changes on disk.
- Upgrade every node of a cluster before using either: an older node keeps the parameter and refuses the value.
- **Documented divergences:**
  - A `term` or `match` on `_ignored` scores 1.0, as on `_routing`, where OpenSearch scores with BM25.
  - Field-level security leaves hidden fields out of `_ignored`, and for its users no query on `_ignored` matches.
    OpenSearch shows their names.
  - `GET` shows `_ignored` at any time. OpenSearch leaves it out of a changed document until the next refresh.
  - `fields` on a `boolean` with a skipped value leaves it out, where OpenSearch fails the search.
