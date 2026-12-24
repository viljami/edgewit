---
title: Upgrading to 10.0
description: In Edgewit 10.0 a node with the search role holds copies that only search, and takes no other role. What to change before you upgrade.
---

In Edgewit 10.0 the role `search` does something, and as in OpenSearch it stands alone. Nothing changes on disk, nothing
has to be reindexed, and a cluster is upgraded [node by node](../../guides/upgrading-a-cluster/) as before.

Nodes that do not set `node.roles` need nothing: the default roles do not include `search`.

## The `search` role

| `node.roles` | 9.x | 10.0 |
|---|---|---|
| `search` | the role did nothing | the node holds [copies that only search](../../guides/clustering/#nodes-that-only-search) |
| `data,search` | a data node | does not start |

The second one ends with:

```text
edgewit: invalid config: node.roles (from node.roles) = ["data", "search"]: search role cannot be combined with any other role on a node
```

Remove `search` from the `node.roles` of such a node before you upgrade it.
