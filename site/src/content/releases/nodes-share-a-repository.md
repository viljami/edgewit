---
version: vNEXT
---

Fix: nodes that wrote the same file into a shared [`fs` repository](../../guides/backups/) at the same time could fail with
`No such file or directory`: a snapshot, or the first writes to indices kept there
