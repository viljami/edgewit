---
title: Upgrading to 19.0
description: Edgewit 19.0 refuses a date format that it cannot read, and shows numbers in docvalue_fields in a format.
---

Edgewit 19.0 [shows numbers in a format](../../guides/formats-in-hits/), and no longer ignores a date `format` with a mistake. Nothing changes on disk, and no index needs a reindex. A client that also works
with OpenSearch needs no change.

| Request | 18.x | 19.0 |
|---|---|---|
| `range` query, aggregation, `fields` or `docvalue_fields` with a date `format` such as `yyyy-MM-dd tt` | answered in the format of the mapping | 400 `Invalid format: [yyyy-MM-dd tt]: Unknown pattern letter: t` |
| `docvalue_fields` with a `format` on a number | 400 | the number as text, such as `"1,234.50"` |
| `docvalue_fields` that name a field twice | the values once | the values for each time |
| `docvalue_fields` on a `float` that holds `0.1` | `0.1` | `0.10000000149011612`, the number that the field keeps |
| `docvalue_fields` on `_doc_count` | nothing | 400 |

## What to do

- **Date formats:** try the saved searches, dashboards and alerting monitors that give a `format`. The error names the pattern and the letter. A `range` query refuses such a `format` on every field.
- **Numbers of a `float`:** read them with `fields`, which shows `0.1` as it was sent.
