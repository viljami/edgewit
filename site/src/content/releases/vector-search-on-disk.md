---
version: 12.1.0
---

`"mode": "on_disk"` on a `knn_vector` field makes vector search four times faster and lets it read a twenty-fifth of the bytes: it compares a sketch of each vector first, then the best in full
