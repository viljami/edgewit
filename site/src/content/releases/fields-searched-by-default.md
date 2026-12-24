---
version: 14.11.0
---

`index.query.default_field` says which fields a search without field names looks in, so an index template that has it, such as
Filebeat's, is stored. `index.highlight.max_analyzed_offset` and `max_analyzer_offset` keep [highlighting](../../guides/highlighting/#long-values) out
of the depths of a long text. `GET /_settings`, `GET /_mappings` and `POST /{index}/_mapping` work as in OpenSearch
