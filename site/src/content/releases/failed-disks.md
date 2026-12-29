---
version: 33.1.0
---

A node whose disk turned read-only or hangs [leaves the cluster](../../guides/clustering/#a-disk-that-fails) until it takes writes again, and the other copies of its shards take over
(`monitor.fs.health.*`)
