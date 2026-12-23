---
version: 7.13.0
---

In a cluster, a `_bulk` operation with an empty source fails alone; before, it took the next action line as its document. Answers that create a document carry `Location` from every node
