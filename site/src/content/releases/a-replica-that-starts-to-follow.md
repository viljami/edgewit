---
version: 26.1.1
---

With `index.replication.type: SEGMENT`, a replica that had indexed writes itself before it began to copy its primary's segments takes them: until now it could refuse every one, and its searches kept showing old documents
