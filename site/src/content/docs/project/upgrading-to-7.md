---
title: Upgrading to 7.0
description: The queries that Edgewit 7.0 refuses because OpenSearch refuses them, and how to find them before you upgrade.
---

Edgewit 7.0 answers a 400 to three queries that 6.x answered and OpenSearch 3 refuses. Nothing changes on disk, nothing
has to be reindexed, and a cluster is upgraded [node by node](../../guides/upgrading-a-cluster/) as before.

Search your clients' code for `match_phrase_prefix` and `case_insensitive`:

| Query | 6.x | 7.0 |
|---|---|---|
| `match_phrase_prefix` on a field that is not `text` | ran a `prefix` query on a `keyword` | 400, `Can only use phrase prefix queries on text fields` |
| `term` with `case_insensitive: true` on a number, a date or an `ip` | ignored the parameter | 400, `does not support case insensitive term queries` |
| `case_insensitive` that is neither `true` nor `false` | read it as `false` | 400, `only [true] or [false] are allowed` |

On a `keyword`, send a `prefix` query instead, which finds the same documents:

```sh
curl 'localhost:9200/logs/_search' -H 'Content-Type: application/json' \
  -d '{"query": {"prefix": {"host": "web-0"}}}'
```

`case_insensitive` in `prefix` and `wildcard` now ignores the case of `a` to `z` only, as in OpenSearch: `CAF` finds
`café`, and `CAFÉ` does not. A `regexp` ignores the case of every letter, as before.

In a cluster, each node answers by its own version until the last one runs 7.0.
