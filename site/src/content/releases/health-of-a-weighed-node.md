---
version: 33.2.0
---

`GET /_cluster/health?local=true&ensure_node_weighed_in=true` tells a load balancer [whether a node takes searches](../../guides/clustering/#share-searches-between-zones): 421 in a zone of weight 0, 424 once it was taken out
