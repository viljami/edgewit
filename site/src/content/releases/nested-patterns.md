---
version: 19.16.0
---

[A query on the objects of a list](../../guides/mappings/#lists-of-objects) is fast with `prefix`, `wildcard`, `regexp` or `fuzzy` on a `keyword`, and as `match`, `multi_match`, `query_string` or `dis_max`: a `prefix` beside a `range` takes 87 ms instead of 4,100 on 200,000 documents
