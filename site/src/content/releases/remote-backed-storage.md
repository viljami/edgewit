---
version: 7.13.0
---

A cluster can [keep its shards in object storage](../../guides/clustering/#keep-shards-in-object-storage): a write is acknowledged once S3, Azure, Google Cloud or a shared directory holds it, and `POST /_remotestore/_restore` brings the shards of a lost node back
