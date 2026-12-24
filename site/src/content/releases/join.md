---
version: 14.9.0
---

[Parents and children](../../guides/parents-and-children/): the field type `join`, the queries `has_child`, `has_parent` and `parent_id`, and the
aggregations `children` and `parent`. Three fixes: an update without a `routing` keeps the one the document has, dynamic templates may map to
`token_count` and `constant_keyword`, and `top_hits` in a cluster reads only the shards that `routing` and `preference` name.
