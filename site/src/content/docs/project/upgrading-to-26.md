---
title: Upgrading to 26.0
description: In Edgewit 26.0, SQL and PPL show every value of a field that has several, and nested fields as lists, as OpenSearch does.
---

Edgewit 26.0 changes what `_plugins/_sql` and `_plugins/_ppl` show of fields with several values. If you use neither, there is nothing to do. Nothing changes on disk.

## What answers differently

`tags` is a `keyword`, `items` is `nested`:

| In the document | Column | 25.x | 26.0 |
|---|---|---|---|
| `"tags": ["new", "gift"]` | `tags` | `"new"` | `["new", "gift"]` |
| `"tags": "new"` | `tags` | `"new"` | `"new"` |
| `"tags": []` | `tags` | `null` | `null` |
| `"items": [{"sku": "shoe"}, {"sku": "hat"}]` | `items` | `{"sku": "shoe"}` | `[{"sku": "shoe"}, {"sku": "hat"}]` |
| `"items": {"sku": "hat"}` | `items` | `{"sku": "hat"}` | `[{"sku": "hat"}]` |

- The type of a `nested` column is `nested` in SQL and `array` in PPL. It was `object` and `struct`.
- `top tags` and `rare tags` count every tag. They counted the first of each document.
- Conditions, groups and functions answer as before. `upper(tags)` still takes the first tag.

## What to do

- **Clients that read rows:** expect a list wherever a document may hold one. A column's `type` is that of one value.
- **To keep one value:** `eval tag = concat(tags, '')` in PPL and `SELECT concat(tags, '')` in SQL give the first.
- **To get a row for each object of a `nested` field:** [`expand`](../../guides/ppl/#take-lists-apart).
