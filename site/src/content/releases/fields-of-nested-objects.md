---
version: 15.0.0
---

Only `nested` queries, sorts and aggregations see the fields of `nested` objects, and
[`include_in_parent` and `include_in_root`](../../guides/mappings/#fields-of-objects-outside-of-nested) show them to the rest, as in OpenSearch. A search
that used such a field without `nested` finds nothing now: [Upgrading to 15.0](../../project/upgrading-to-15/).
