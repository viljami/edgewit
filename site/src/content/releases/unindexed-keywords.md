---
version: 7.4.0
---

Large `keyword` values with `"index": false` and `"doc_values": false` no longer hold up writes: refreshing 20 MB of them takes 0.02 s instead of 2.7 s
