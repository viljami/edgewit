---
version: 23.9.0
---

`GET /_plugins/_knn/warmup/{index}` reads the vectors of an index into memory, so the first search after a restart does not wait for the disk. `POST /_plugins/_knn/clear_cache/{index}` answers too
