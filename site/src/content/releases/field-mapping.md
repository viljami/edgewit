---
version: vNEXT
---

[`GET /{index}/_mapping/field/{fields}`](../../guides/mappings/#look-up-one-field) shows the mapping of single fields. Mappings
leave out the fields that a role hides with `fls`, and `GET /{index}` and `GET /{index}/_mapping` take `ignore_unavailable`,
`allow_no_indices` and `local`
