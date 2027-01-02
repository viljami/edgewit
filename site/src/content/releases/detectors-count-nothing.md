---
version: 38.0.0
---

[Detectors](../../guides/anomaly-detection/) see an interval without documents as OpenSearch does: a sum or a count is 0, so they notice when documents stop coming. `_suggest` says which interval, history and delay suit your documents
