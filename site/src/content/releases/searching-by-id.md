---
version: 14.2.0
---

`_id`, `_index` and `_seq_no` in queries, sorts, aggregations and `docvalue_fields`, and `SELECT _id, _index` in SQL. Until now only the
`ids` query found a document by its `_id`: a `term` on `_id` found nothing, so a `must_not` around it left nothing out, in
`_delete_by_query` too
