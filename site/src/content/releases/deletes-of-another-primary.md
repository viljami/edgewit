---
version: vNEXT
---

Fix: after a failover, a document deleted by the new primary could come back, and another one be missing, on a replica with segment replication and in the repository of a remote-backed index
