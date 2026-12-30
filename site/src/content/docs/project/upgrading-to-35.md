---
title: Upgrading to 35.0
description: In Edgewit 35.0, what stands beside source= in a PPL query is searched for, as in OpenSearch. Conditions with calculations or functions belong in where.
---

Edgewit 35.0 changes how PPL reads what stands right after `source=…`. Nothing changes on disk, and in a cluster the nodes can be upgraded one by one.

You are affected if you send PPL queries, or have [monitors](../../guides/alerting/) that do, with a condition before the first `|`. Queries that start with
`source=logs | …` work as before.

## Move conditions into `where`

Older versions read a condition there, as `where` does. OpenSearch [searches for words and values](../../guides/ppl/#search-for-words), and so does Edgewit now. Simple comparisons
of a field with a value still find the same documents:

| Query | Since 35.0 |
|---|---|
| `source=logs status >= 500` | as before |
| `source=logs level = 'error' and status = 500` | as before |
| `source=logs status + 1 > 500`, `length(host) > 3`, `host is null` | a 400 |
| `source=logs status between 400 and 499`, `host like 'web%'` | **looks for the words** `status`, `between`, `400`, …: mostly no documents, without an error |
| `source=logs first = second` | **looks for the text** `second` in the field `first` |
| `source=logs a = 1 or b = 2 and c = 3` | **`or` binds first**: `(a = 1 or b = 2) and c = 3` |

For all but the first two, write `source=logs | where …`. That works in older versions too, so you can change the queries before you upgrade.

## Texts are analyzed

On a `text` field, `message = 'payment failed'` finds the phrase in a longer text, whatever its case. `| where message = 'payment failed'` compares as before.
