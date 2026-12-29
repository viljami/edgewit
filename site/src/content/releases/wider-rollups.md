---
version: 34.0.0
---

A [rollup job](../../guides/rollups/#the-job) that reads another job's summaries is refused unless its buckets are filled by theirs: `90m` out of `1h` gave wrong sums. `cluster.info.update.interval` is at least `10s`
