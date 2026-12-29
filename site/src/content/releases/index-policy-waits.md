---
version: 30.2.0
---

An index policy [waits before it tries a failed action again](../../guides/ingestion/#shrink-what-you-keep), as `retry.backoff` and `retry.delay` say. Until now it tried on every run
