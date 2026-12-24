---
version: vNEXT
---

Security fix: the `inner_hits` of a [`collapse`](../../reference/compatibility/) on a single node showed documents that the alias's
`filter`, or the role of the user (document-level security), hides. Upgrade if you rely on either. Clusters were not affected
