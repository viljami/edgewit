---
version: 11.0.0
---

Security fix: a user who may write monitors could stop a node with a message template of a few hundred bytes. Messages, alerts and
monitors have [limits](../../guides/alerting/) now
