---
version: 20.1.1
---

A [`has_parent`](../../guides/parents-and-children/#join-or-nested) query that at least 16,384 parents and a quarter of the ids match finds the children of those parents only. Since 19.13.1 it found every child of the shard, also in a role's document filter. `has_child` with `min_children: 0` no longer finds parents without a match either
