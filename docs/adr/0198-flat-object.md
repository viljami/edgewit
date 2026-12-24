# 0198. `flat_object` fields

Status: accepted. Spec §4 (mappings).

## Context

Labels, headers and tags have keys that nobody knows beforehand. Under `dynamic: true` each key becomes a field, until the index meets
its limit of 1,000 fields. OpenSearch's `flat_object` takes the whole object as one field.

## Decision

- **Each value in the object is a keyword twice**: of the field (`labels`) and of its own path (`labels.app.name`). OpenSearch keeps
  `path=value` terms instead. A path as its own keyword needs no code of its own in queries, sorts and aggregations: `fields::lookup`
  answers `keyword` for the field and for any path inside it.
- **The mapping has one field, whatever the documents hold.** A key never adds one, and `GET _mapping` shows
  `{"type": "flat_object"}`. The values of a path are a column of the segment, as those of a mapped keyword are. 10,000 documents
  that each bring a key of their own take 0.96 MB, against 0.55 MB in OpenSearch, and the mapping stays at 70 bytes.
- **The field itself has no doc values**, as in OpenSearch: sorting or aggregating on `labels` is its 400, on `labels.app` works.
- **`index: false`** is the only parameter. Such a field is searched from its columns, as a `keyword` with `index: false` is.
- **An alias of a `flat_object` reaches its paths**: with `l` for `labels`, `l.app` is `labels.app`.
- **Security:** a search of `labels` finds the values of every key. A role whose field-level security hides `labels.secret`, or a
  pattern that could name it, therefore cannot search `labels` or any path in it; `_source` still shows the rest. In an index with
  masked fields, an alias of a `flat_object` is not in the mappings of the role.

## Checked

Every answer of the compat tests comes from OpenSearch 3.10.1: 27 queries on 12 fields and paths, 9 mappings, 9 updates, 11 documents,
dynamic templates, `nested` objects and `_field_caps`. 882 answers were compared by hand; those that differ are named here.

## Consequences

- **What works here and not in OpenSearch 3.10.1:** sorting on a path (there a 400), `terms` and `cardinality` on a path (there with keys
  such as `java.lang.Object@30bf23f1` and counts of other paths), a regular expression with an `|` on a path, and highlighting.
- **Documented divergences:**
  - `labels.a` finds only values of `a`. In OpenSearch, `{"a=b": "c"}` is also the value `b=c` of `a`.
  - Edit distance counts the letters of the value, not those of `path=value`, so `fuzzy` on a path finds fewer.
  - `fields` with a path shows the values of the path; OpenSearch shows the whole object for any path. The text of a whole object has its
    keys in order.
  - Numbers are the text of their value, as in `keyword`: `1.50` is `1.5`.
  - `match_bool_prefix` takes its last word as a prefix.
  - An alias may name a path inside a `flat_object`. OpenSearch accepts the mapping and finds nothing.
  - One document can have 100,000 different paths in its `flat_object` fields, and the paths of all its values 16 MiB; more is a 400.
    OpenSearch has no limit. Every path is a column and every value is kept with its path, so a document of 67 MB with 5 million keys
    stopped a node with 3 GB.
  - It cannot be a multi-field. SQL calls the field a `keyword`.
