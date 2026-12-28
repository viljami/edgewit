---
version: 25.11.0
---

[Nodes give their primaries away](../../guides/clustering/#replace-nodes) before you stop them: `/_cluster/deployment/{deployment_id}/drain`, and `finish` once the new nodes have taken over
