---
title: Upgrading to 17.0
description: Edgewit 17.0 refuses nine kinds of requests and values that OpenSearch refuses too. What they are, and how to find them before you upgrade.
---

Edgewit 17.0 answers nine kinds of mistakes with an error, as OpenSearch 3.10.1 does. A client that also works with OpenSearch needs no
change. Nothing changes on disk, and no index needs a reindex.

## Searches

| Request | 16.x | 17.0 |
|---|---|---|
| `"minimum_should_match": "x"` | counted as 0 | 400 `For input string: "x"` |
| `{"size": 1, "size": 2}` | the last one counted | 400 `Duplicate Object property "size"` |
| `from: 10` with `search_after` | skipped 10 hits | 500, as in OpenSearch |
| `collapse.inner_hits` without `name` | named after the field | 400 `Field name cannot be null` |
| `{"exists": {"field": ""}}` | no document | 400 `field name is null or empty` |
| `"boost": "Infinity"` | scores of `null` | 400 `boost must be a positive float` |
| `{"range": {"n": {"lte": 3000000000}}}` on an `integer` | every document | 400 `Value [3000000000] is out of range for an integer` |

The limits are those of a 32-bit number for `byte`, `short` and `integer`, and of a 64-bit number for `long`.
SQL and PPL still take any number: `WHERE n < 3000000000` finds every row.

## Documents

| Value | 16.x | 17.0 |
|---|---|---|
| `{"a": 1, "a": 2}` | the last one counted | 400 `failed to parse` |
| `"1d"` or `" 1"` for a `long` | 1 | 400 |
| more than 32,766 bytes in a `keyword` or `wildcard` | kept | 400, unless `ignore_above` is lower |

In a `_bulk` request only that document fails.

## What to do

- **Open ranges:** leave out `lte` where you sent a large number for "no limit".
- **Pages:** leave out `from` when you send `search_after`.
- **Long texts in a `keyword`:** set `ignore_above` on the field, which leaves the value out of the index and keeps it in `_source`. Dynamic
  mappings set it to 256. `PUT /{index}/_mapping` changes it without a reindex.
- **Equal names in JSON:** most JSON libraries cannot write them. Look at bodies that are put together from texts.
- **Documents you already have** stay as they are, are found as before, and can be updated. `_reindex` refuses those that break a rule above.

`query_string` now obeys `"escape": true`: `a*` with it is a search for the word `a`. Before, the parameter had no effect.

## In a cluster

Upgrade one node at a time, as always. Until every node runs 17.0, a request may be answered by either rule.
