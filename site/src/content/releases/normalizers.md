---
version: 7.12.0
---

[Normalizers](../../guides/custom-analyzers/#normalizers): `keyword` fields that ignore case or accents, and
`split_queries_on_whitespace`. In a cluster, upgrade every node before you use one. A `wildcard` with `case_insensitive`
keeps the case of an escaped letter, and `multi_match` names the field OpenSearch names in an error
