---
version: vNEXT
---

[Old indices move to cheaper nodes](../../guides/clustering/#old-indices-on-cheaper-nodes) with the role `warm`, and back, while they are written to and searched: `POST /{index}/_tier/warm` and `/hot`, `POST /_tier/_cancel/{index}`, `GET /{index}/_tier` and `GET /_tier/all`
