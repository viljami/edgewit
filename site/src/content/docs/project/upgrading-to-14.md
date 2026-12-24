---
title: Upgrading to 14.0
description: Edgewit 14.0 refuses parts of histogram, terms and composite requests that it took and ignored. What to check before you upgrade.
---

Nothing changes on disk, and documents need no change. These parts of an aggregation are now a 400, as in OpenSearch:

| Request | 13.x | 14.0 |
|---|---|---|
| `"order": {}` or `"order": []` | taken, no effect | a 400; leave `order` out |
| `extended_bounds` of a `histogram` with a date or another text without a number | ignored | a 400; use numbers |
| `min_doc_count`, `keyed`, `extended_bounds` in a source of `composite` | ignored | a 400; leave them out |
| `size` in a `terms` source, `offset` in a `histogram` source | ignored | a 400; `size` belongs to the `composite` itself |

Two orders change:

- `"order": {"_count": "asc", "_key": "desc"}` sorts by `_key` alone, the last name in the object. For both, write a list:
  `[{"_count": "asc"}, {"_key": "desc"}]`.
- Buckets sorted by a `min`, `max` or variance without values: an empty `min` is the greatest, an empty `max` the least, and an empty
  variance comes last.
