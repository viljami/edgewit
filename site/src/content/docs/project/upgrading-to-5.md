---
title: Upgrading to 5.0
description: What Edgewit 5.0 changes to match OpenSearch, and what to check before you move a 4.x node.
---

Edgewit 5.0 changes one behavior to OpenSearch's: a `nested` query matches within one object. Nothing changes on disk,
nothing has to be reindexed, and a cluster is upgraded [node by node](../../guides/upgrading-a-cluster/) as before.

A `nested` query now finds a document only when **one object** of the list holds the whole inner query. Edgewit 4.x also
found documents whose conditions held on different objects: an order with a red shirt and a blue hat was found by a
search for a red hat.

- **Searches with `nested` can find fewer documents.** The ones they lose are those OpenSearch does not find either.
- **To let the conditions hold on different objects,** give each condition a `nested` query of its own, side by side in a
  `bool`:

  ```json
  {
    "query": { "bool": { "must": [
      { "nested": { "path": "items", "query": { "term": { "items.color": "red" } } } },
      { "nested": { "path": "items", "query": { "term": { "items.kind": "hat" } } } }
    ] } }
  }
  ```

- **`score_mode` and `ignore_unmapped` work.** Edgewit 4.x accepted and ignored them. Without `ignore_unmapped`, a
  `path` that is not a `nested` field is an error, as in OpenSearch.
- **Broad `nested` queries take longer,** because the objects of every document that may match are read. On a million
  documents with five objects each, a query that matches 226,084 of them takes 6 s, where 4.x took 0.05 s; one narrowed
  to 1,000 documents by a `filter` beside it takes 18 ms. 13.0.0 answers most such queries without reading the objects.

New in 5.0 for these fields: `inner_hits` shows which objects matched, and the `nested` and `reverse_nested` aggregations
count objects. See [Lists of objects](../../blog/lists-of-objects/) and [Mappings](../../guides/mappings/).
