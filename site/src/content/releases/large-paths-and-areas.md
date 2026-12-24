---
version: 11.0.0
---

Security fix: one document, or a `_bulk` of 4 MB, with very many or very long paths in a [`flat_object`](../../guides/mappings/#an-object-with-unknown-keys)
could stop a node, and an area with very many corners held a core for minutes. Both have limits now, and documents that wait to be
indexed count by their size
