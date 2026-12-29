---
version: 33.1.0
---

A cluster can [name the nodes that may join](../../guides/clustering/#name-the-nodes), by their certificates, with `security.nodes_dn` or `/_plugins/_security/api/nodesdn`, as in OpenSearch. Until now any certificate of the authority was enough, also a web server's: name your nodes if yours signs for more than the cluster
