---
version: 36.2.0
---

[Scripts in aggregations](../../guides/scripts/#compute-over-many-documents): a `script` in place of a field or on its values, `scripted_metric`, and all of
Painless in `bucket_script`, `bucket_selector`, `moving_fn` and `script_heuristic`. In a cluster, any node can name a stored script. The `timeout`
of a search now stops scripts between any two documents, and a script that a role forbids on `nested` objects is a 403
