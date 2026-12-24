---
title: Upgrading to 16.0
description: In Edgewit 16.0 queries do not find documents by the real value of a masked field, as in OpenSearch. Who is affected, and what to do.
---

Read on if a role of yours has [`masked_fields`](../../guides/users-and-roles/#field-masking). Users without masks find what they found
before, and nothing changes on disk.

A masked field shows `555-XXXX` in place of `555-0199`. In 15.x a query still compared the real value, so a user could guess it: a
`range` query says whether a value is above or below, and 20 of them find one in a million. Now queries do not see the field, as in
OpenSearch. For a user whose role masks `ssn`:

| Request | 15.x | 16.0 |
|---|---|---|
| `{"term": {"ssn": "123-45-6789"}}` | the document with that number | no document |
| `{"range": {"ssn": {"gte": "5"}}}` | the documents above it | no document |
| `{"bool": {"must_not": [{"term": {"ssn": "123-45-6789"}}]}}` | all but that document | every document |
| `query_string` and `multi_match` over all fields | also words of `ssn` | the fields that are not masked |
| `{"exists": {"field": "ssn"}}` | the documents with a number | the same |
| `terms`, `composite` and sorts on `ssn` | 403 | the masks |

`_count`, `_delete_by_query`, filters in aggregations and `WHERE` in SQL do the same. **Check a `_delete_by_query` with a `must_not` on a
masked field first:** it would delete more documents.

The `dls` query of a role reads the real values as before.

## What to do

- **A user who has to search by the real value** needs a role that does not mask the field.
- **To search by a part of it,** index that part as a field of its own, such as `phone_area`, and mask only `phone`. A sub-field with its
  own name, such as `phone.area`, is masked only if the role names it.

## In a cluster

Upgrade one node at a time, as always. Until every node runs 16.0, aggregations and sorts on masked fields stay a 403, and a node on 15.x
still compares real values in queries.
