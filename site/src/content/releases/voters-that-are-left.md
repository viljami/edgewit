---
version: 12.0.0
---

Taking a node out of the votes, or a zone out of service, while another cluster manager node is down could leave the
cluster unable to change anything until that node was back. Such a request is [refused now](../../guides/clustering/#removing-a-node-for-good)
