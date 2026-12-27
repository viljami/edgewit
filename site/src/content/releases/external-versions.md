---
version: 23.0.0
---

Writes take the [`version` of another system](../../guides/ingestion/#keep-the-order-of-another-system), so that a late change of a database row is refused, in a document's URL, `_bulk` and `_reindex`. `_bulk` also takes `op_type`, and every write `require_alias`
