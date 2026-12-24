---
version: 13.2.0
---

[Search templates](../../guides/search-templates/): `_search/template`, `_msearch/template` and `_render/template` with mustache as OpenSearch writes it, stored at `_scripts/{id}`. Messages of alerts use the same templates, so `{{#url}}` and `{{#join delimiter='; '}}` work there too
