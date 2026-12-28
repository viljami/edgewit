---
version: 28.4.0
---

[Admission control](../../guides/sharing-a-node/#refuse-new-work-when-the-node-is-busy): with `admission_control.transport.mode: enforced`, a node whose processors or disk are
95 % busy answers 429 to new searches and writes, with OpenSearch's settings and numbers
