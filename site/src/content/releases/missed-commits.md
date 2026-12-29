---
version: 33.1.0
---

A replica with [segment replication](../../guides/clustering/#segment-replication) that missed a refresh looks for it by itself within 10 seconds. Until now its
searches showed old documents until the next write
