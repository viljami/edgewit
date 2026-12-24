---
version: 10.0.0
---

What `split_document` makes of a request counts towards `indexing_pressure.memory.limit`. Before, a request of 282 KB could take 1.4 GB and stop a node with little memory; now its documents get a 429 when there is no room
