---
version: 20.2.0
---

Index settings that [say how an index is asked](../../guides/configuration/#refuse-searches-with-a-wrong-field-name): `index.query.parse.allow_unmapped_fields: false` refuses a search with a wrong field name, and `index.query_string.lenient`, `index.query.max_nested_depth`, `index.analyze.max_token_count` and `index.write.wait_for_active_shards` work too
