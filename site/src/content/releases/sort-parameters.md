---
version: 7.13.0
---

`sort` follows `missing` with a value, `mode`, `unmapped_type` and `numeric_type`, which it used to accept and ignore. An
unknown parameter, `format` among them, is now a 400 as in OpenSearch. `search_after` on a `float` field no longer repeats
the last hit of the page before
