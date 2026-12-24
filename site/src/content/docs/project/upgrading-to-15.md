---
title: Upgrading to 15.0
description: In Edgewit 15.0 only nested queries, sorts and aggregations see the fields of nested objects, as in OpenSearch. How to find the searches that change, and what to do.
---

Read on if a mapping of yours has a field of type `nested`. Other indices answer as before, and nothing changes on disk.

A field inside a `nested` object belongs to the object, not to the document. In 14.x a search could still use it as if it were the
document's own. Now it finds nothing there, as in OpenSearch. With `items` mapped as `nested`:

| Request, not inside `nested` | 14.x | 15.0 |
|---|---|---|
| `{"term": {"items.color": "red"}}` | the orders with a red item | no order |
| `{"bool": {"must_not": [{"term": {"items.color": "red"}}]}}` | the orders without one | every order |
| `query_string` and `multi_match` over all fields | also words of the items | the order's own fields |
| `"sort": "items.price"` | by the prices of all items | every order as if it had none |
| `{"terms": {"field": "items.color"}}` | the colors | no bucket |
| `docvalue_fields: ["items.color"]` | the colors | nothing; `fields` still shows them |

The same goes for the query of an alias, and for the documents that a [role](../../guides/users-and-roles/) may see. **Check a role with a
`must_not` on such a field first:** its users would see more documents.

## What to do

- **Write the search with `nested`.** It names the objects, and does the same in 14.x, so you can change searches before you upgrade:

  ```json
  GET /orders/_search
  { "query": { "nested": { "path": "items", "query": { "term": { "items.color": "red" } } } } }
  ```

- **Or give the document the values** with [`include_in_root`](../../guides/mappings/#fields-of-objects-outside-of-nested), and the old search works
  as it did. It cannot be added to an index that is there, so create a new one with 15.0 and copy the documents with `_reindex`.

## Mappings

`PUT /{index}/_mapping` no longer turns an object into a `nested` one, or back. It is a 400, as in OpenSearch: documents and searches
from before would mean something else.
