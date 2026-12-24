---
version: 10.0.0
---

[Nodes that only search](../../guides/clustering/#nodes-that-only-search): `index.number_of_search_replicas` puts copies of a remote-backed index on nodes with the `search` role, searches read those, and `POST /{index}/_scale` leaves an index that gets no more writes only them. **Breaking:** a node with `search` beside another role does not start, as in OpenSearch; [remove `search` from its `node.roles`](../../project/upgrading-to-10/)
