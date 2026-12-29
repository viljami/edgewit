---
version: 30.1.0
---

A cluster [spreads primaries evenly](../../guides/clustering/#spread-the-primaries) when you ask for it, moves two copies at a time, and keeps the copies of a shard on different machines with `same_shard.host`
