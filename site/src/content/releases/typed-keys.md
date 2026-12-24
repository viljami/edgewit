---
version: 13.2.0
---

[`typed_keys`](../../guides/clients/#typed-keys) in `_search` and `_msearch`, which the Java client needs, and the other URL parameters clients send. `size` and `from` in the URL win over the body, and a header of `_msearch` may name indices that are missing (`ignore_unavailable`)
