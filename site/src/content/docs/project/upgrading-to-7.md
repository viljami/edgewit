---
title: Upgrading to 7.0
description: The queries that Edgewit 7.0 refuses or reads as OpenSearch does, and how to find them before you upgrade.
---

Edgewit 7.0 refuses six queries that OpenSearch 3 refuses, and reads `simple_query_string` as OpenSearch reads it.
Nothing changes on disk, nothing has to be reindexed, and a cluster is upgraded [node by node](../../guides/upgrading-a-cluster/) as before.

## Refused queries

Search your clients' code for `match_phrase_prefix`, `case_insensitive` and `query_string`:

| Query | 6.x | 7.0 |
|---|---|---|
| `match_phrase_prefix` on a field that is not `text` | ran a `prefix` query on a `keyword` | 400, `Can only use phrase prefix queries on text fields` |
| `term` with `case_insensitive: true` on a number, a date or an `ip` | ignored the parameter | 400, `does not support case insensitive term queries` |
| `case_insensitive` that is neither `true` nor `false` | read it as `false` | 400, `only [true] or [false] are allowed` |
| `query_string` with an empty group, `fox ()` | found every document | 400, `Failed to parse query` |
| `query_string` with an unknown `type` | ignored the parameter | 400, `unknown type` |
| `simple_query_string` with an unknown name in `flags` | ignored the parameter | 400, `Unknown simple_query_string flag` |

The types `cross_fields`, `phrase_prefix` and `bool_prefix` of a `query_string`, which 6.x ignored, are a 400 in 7.0.0.
`phrase_prefix` and `bool_prefix` work since vNEXT.

On a `keyword`, send a `prefix` query instead, which finds the same documents:

```sh
curl 'localhost:9200/logs/_search' -H 'Content-Type: application/json' \
  -d '{"query": {"prefix": {"host": "web-0"}}}'
```

`case_insensitive` in `prefix` and `wildcard` now ignores the case of `a` to `z` only, as in OpenSearch: `CAF` finds
`café`, and `CAFÉ` does not. A `regexp` ignores the case of every letter, as before.

## Queries with other results

| Query | 6.x | 7.0 |
|---|---|---|
| `simple_query_string`: `new -york` | documents with `new` and without `york` | documents with `new`, and those without `york`; write `new + -york` for both |
| `simple_query_string`: `a \| b + c` | documents with `b` and `c` | documents with `c` and either of `a` and `b` |
| `simple_query_string` with `flags` | read every operator | reads the operators in `flags` |
| `simple_query_string`: `quikc~1`, `"new city"~2` | looked for the word `quikc~1`, ignored the `~2` | finds `quick`, and `new york city` |
| `query_string` with `type: phrase` | looked for each word | looks for the phrase |
| An empty `query_string` or `simple_query_string` | every document | none |
| `terms` and `range` on a `text` field | 400, or no documents in a `query_string` | the documents with those words |

In a cluster, each node answers by its own version until the last one runs 7.0.
