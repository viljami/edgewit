---
version: 12.0.0
---

[`expand_wildcards`, `ignore_unavailable` and `allow_no_indices`](../../guides/clients/) work on every endpoint that takes an index
expression, as in OpenSearch. **Breaking:** `closed`, `hidden` and `none` no longer reach open indices (`DELETE
/logs-*?expand_wildcards=none` deleted them), and wildcards in `GET /{index}`, `_mapping`, `_settings` and `_resolve/index` leave
closed indices out
