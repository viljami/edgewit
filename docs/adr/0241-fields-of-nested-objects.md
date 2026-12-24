# 0241. Only `nested` sees the fields of nested objects

Status: accepted. Spec §3 (mappings) and §5 (search). Replaces the last consequence of ADR 0117, and the divergences on fields of objects in
ADR 0230.

## Context

A document's columns and terms have the values of all its `nested` objects (ADR 0117). A query, sort or aggregation outside of `nested`
read them, where OpenSearch, which keeps each object as a document of its own, finds nothing. So `must_not` on such a field left out
documents that OpenSearch finds, `missing` counted fewer, and a multi-field search scored by words that only objects have.
OpenSearch's way to see them outside, `include_in_parent` and `include_in_root`, was refused.

## Decision

- **Who has a field.** `Mappings::holds(scope, path)` tells whether the documents, or the objects at `scope`, have the field at `path`:
  those of the innermost `nested` object around it, and what `include_in_parent` (one level up, and on from there by the parent's own) and
  `include_in_root` add.
- **Nothing changes on disk.** The values of all objects stay in the document's columns: they find the candidates of a `nested` query.
  What runs on documents leaves them out:
  - `search::outside` marks each clause that names a field no document has. It is compiled for its errors, and finds nothing, or what its other
    fields find.
  - Sorts, doc values, functions, slices and aggregations read no column of such a field.
- **Objects** in memory get the values of the objects inside them that are included.
- **The two parameters** never change, nor does an object become `nested` or stop to be: `PUT /{index}/_mapping` refuses it, as OpenSearch does.

## Consequences

- Breaking: a search that named such a field without `nested` finds nothing now. The upgrade page says how to find and change it.
- A role's query (document-level security) follows the same rule.
- Existing indices need no reindexing. One that should have `include_in_root` does, as in OpenSearch.
- **Documented divergences:**
  - OpenSearch adds a clause that leaves out the objects to a query that names such a field. `_validate/query` does not show it, and it does
    not count towards the clause limit.
  - Text that is included scores with statistics that count an object's words once. OpenSearch counts each copy.
  - `include_in_root` beside `include_in_parent` on an outermost object: OpenSearch refuses the same mapping again and takes one without
    `include_in_root`. Edgewit takes the same and refuses the other.
  - A `bool` with a `nested` query in `must` and the same query in `must_not` without `nested` finds its documents. OpenSearch finds none, though it
    does with the first in `filter`.
