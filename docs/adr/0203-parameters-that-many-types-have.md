# 0203. Parameters that many field types have

Status: accepted. Spec §4 (mappings). Continues ADRs 0112 and 0162.

## Context

An index that comes from OpenSearch often has `null_value`, `copy_to`, `coerce` or `meta` in its mappings. Edgewit refused them, so
the mapping had to be edited before the documents could move.

## Decision

- **The parameters are kept with the field's other options**, as `index` and `ignore_above` are. `GET`, templates, snapshots and
  the catalog had no change of format. In a cluster, a node of an older release shows the parameters and does not follow them, so
  every node is upgraded first.
- **`copy_to` writes the copies into the document before it is read.** Checking a document, mapping its new fields and indexing it
  then need no code for copies, and refuse and add what they would for a value of the client. `_source` is not touched.
- **`null_value` is put in while the index reads a document**, so that a multi-field has its own, and a copied `null` has that of the
  field it is copied to.
- **What OpenSearch reads and forgets, Edgewit forgets too**: `similarity`, `index_options` and `boost` on types that have none.
  What would change a score, and Edgewit does not have, is refused by name.

## Checked

23 compat tests on OpenSearch 3.10.1 cover 17 types, 37 values, 11 updates, 6 refused targets and 81 documents.

## Consequences

- **Documented divergences** (spec §4):
  - The `fields` of a search and highlighting show the own values of a field that others are copied to. OpenSearch reads the paths of
    all of them in `_source`, and shows nothing if one is missing.
  - A `null` copied to a field that is not mapped yet adds nothing. OpenSearch refuses the document with an error about its own code.
  - `index.mapping.coerce` was refused at first. Now it is the `coerce` of every number field without one, and changes only while
    the index is closed. So were `similarity: boolean`, `index_options` below the default and a `boost` other than 1,
    until ADR 0209.
- A document with copies is cloned three times on its way into the index. Mappings without `copy_to` are not affected.
