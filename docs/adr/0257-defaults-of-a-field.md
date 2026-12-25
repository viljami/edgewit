# 0257. The defaults of a field's mapping

Status: accepted. Spec §4. Amends ADR 0206.

## Decision

- `include_defaults=true` in `_mapping/field` puts what the field sets over a table of the defaults of its type (`by_field::defaults`), recorded from OpenSearch 3.10.1 for 31 types. `index.mapping.ignore_malformed` and
  `index.mapping.coerce` change them, and the analyzers of a search follow that of the index.
- A table, because the code keeps only what a mapping sets, and a default that Edgewit does not read (`skip_list`) is shown too.

## Where Edgewit differs

- The hidden fields that OpenSearch keeps for a percolator and for `index_prefixes` are not listed, as without `include_defaults`.
- A type without a table, such as `knn_vector`, shows what it sets.
