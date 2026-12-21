# 0078. Dynamic templates

Status: accepted. Spec §4 (mappings). Builds on ADR 0026 (dynamic mapping) and ADR 0077 (date and numeric
detection). Third milestone of "mappings that tune themselves".

## Context

`dynamic: true` gave every new field OpenSearch's default type. Clients and index templates written for OpenSearch
use `dynamic_templates` to pick other types by field name, path or detected type (`*_id` as `keyword`, every string
as `keyword`, numbers as `integer`), and OpenSearch 2.x added two `dynamic` values that map only what a template
matches: `strict_allow_templates` and `false_allow_templates`. Edgewit refused all of this.

## Decision

- **OpenSearch's `DynamicTemplate`, rule for rule.** Templates are checked in order and the first that matches maps
  the field. `match` and `unmatch` test the field name, `path_match` and `path_unmatch` its full dotted path,
  `match_mapping_type` the detected type (`object`, `string`, `long`, `double`, `boolean`, `date`, or `*`), with
  `*` wildcards or, under `match_pattern: regex`, a regular expression that must match the whole text.
  `{name}` and `{dynamic_type}` are replaced in the mapping's keys and strings; a mapping without `type` takes the
  detected type (`text` for a string, `float` for a double). A date template without `format` keeps the format
  detection found. Objects match too, so a template can make an object `enabled: false` or `strict`.
- **Detection feeds the types.** With `numeric_detection`, `"12"` is a `long` for `match_mapping_type`; a detected
  date is a `date` (ADR 0077).
- **The new fields are written as a mapping body and parsed as one.** A template's mapping is checked exactly as a
  mapping given by hand: an unsupported parameter refuses the document with the same error. A type that does not
  exist gets OpenSearch's "failed to find type parsed [x] for [field]".
- **`strict_allow_templates` and `false_allow_templates`** map a new field only when a template matches it; any
  other new field is refused (`strict_dynamic_mapping_exception`, "mapping set to strict_allow_templates, ...") or
  ignored. A new object needs a template too, and its fields inherit the mode.
- **Kept, shown and merged as OpenSearch does.** `GET _mapping` shows each template with `match_mapping_type: "*"`
  only when nothing else selects fields and `match_pattern` only when it is `regex`. `PUT _mapping` replaces the
  whole list. Index and component templates merge it by name: a later template with the same name takes its place,
  a new one goes last. Errors use OpenSearch's messages, including the Java `Map.toString` of a template without a
  selector, in `HashMap` order.

## Consequences

- The `binary` and `knn_vector` `match_mapping_type` values are accepted, as in OpenSearch, but never match:
  Edgewit detects neither type.
- Field parameters Edgewit does not support (`copy_to`, `meta`, analyzers other than its own) are refused in a
  template's mapping when it is applied, as in a hand-written mapping.
