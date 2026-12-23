---
version: 8.0.0
---

[Synonyms that change with a request](../../guides/custom-analyzers/#change-synonyms-with-a-request): `PUT /_synonyms/{set}`
stores up to 10,000 rules, and the next search on every node uses them, without closing an index or a file on each node.
OpenSearch does not have it yet. `updateable: true` in a synonym filter works as in OpenSearch
