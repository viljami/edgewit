---
version: 24.1.0
---

[Rollover in ISM policies](../../guides/ingestion/#a-day-but-not-an-empty-one): groups of conditions that must hold together (`any_of`), no new index while the current one is empty (`prevent_empty_rollover`), the aliases carried over (`copy_alias`) and indices passed over (`rollover_skip`). `min_primary_shard_size` and `max_primary_shard_size` measure the largest shard, no longer the whole index
