---
version: 28.0.0
---

[12 settings of SQL and PPL](../../guides/sql/#limits-and-defaults): `plugins.query.size_limit` for answers of more or fewer than 10,000 rows, how long a cursor
lives, what `patterns` and `rex` do by default. PPL has [right, full and cross joins](../../guides/ppl/#join-two-indices) once
`plugins.calcite.all_join_types.allowed` is set. `LIMIT 10 OFFSET 20000` works. **Breaking:** groups and computed rows end at 10,000 too
