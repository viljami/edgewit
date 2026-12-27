---
version: 25.10.0
---

[Security analytics](../../guides/security-analytics/): a detector holds every new document against [Sigma](https://sigmahq.io/) rules, keeps what it finds, puts together what belongs together and sends a message, with the API of OpenSearch's plugin. You bring the rules. Making a [monitor of new documents](../../guides/alerting/) in a cluster no longer hangs
