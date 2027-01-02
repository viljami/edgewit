---
version: 37.7.0
---

A field of the type [`semantic`](../../guides/semantic-search/#one-field-that-does-it-all) embeds its own text: with a `model_id` in the mapping, documents need no pipeline and `neural` queries no model. Long texts are cut into parts with
`chunking`
