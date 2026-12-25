---
version: 19.0.0
---

`docvalue_fields` shows [numbers in a `format`](../../guides/formats-in-hits/), such as `1,234.50`. A date `format` that cannot be read, such as `yyyy-MM-dd tt`, is a 400 in queries, aggregations and hits; until now it was ignored ([Upgrading to 19.0](../upgrading-to-19/)).
