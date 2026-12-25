---
version: 18.0.0
---

[`rewrite`](../../guides/ranking-by-parts-of-words/) scores the words that `prefix`, `wildcard`, `regexp` and `fuzzy` queries find, with every method of OpenSearch. `query_string` reads it too. `1M` as a length of time is a 400, no longer a minute, and so is an `after` that a source of `composite` cannot read ([Upgrading to 18.0](../upgrading-to-18/)).
