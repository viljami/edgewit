---
title: Upgrading to 12.0
description: Edgewit 12.0 reads geohashes, expand_wildcards, norms and a lone star in a query string as OpenSearch does, and refuses some values and mappings it took. What to check before you upgrade.
---

Five things may need a change:

- [Requests with `expand_wildcards`](#wildcards-and-closed-indices), and wildcards that should show closed indices.
- [Points written as geohashes](#geohashes): write them once more.
- [Documents with values that are now refused](#values-that-are-refused).
- [Query strings](#query-strings) with a lone `*`, or with `minimum_should_match`.
- [Mappings with `norms` or `store`](#norms-and-store).

Nothing changes on disk, and a cluster is upgraded [node by node](../../guides/upgrading-a-cluster/) as before.

## Wildcards and closed indices

`logs-1` is open and `logs-2` closed:

| Request | 11.x | 12.0 |
|---|---|---|
| `GET /logs-*`, `/logs-*/_mapping`, `/logs-*/_settings`, `/_resolve/index/logs-*` | both | `logs-1` |
| the same with `expand_wildcards=open,closed` | both | both |
| `DELETE /logs-*?expand_wildcards=closed` | deletes both | deletes `logs-2` |
| `DELETE /logs-*?expand_wildcards=none` | deletes both | deletes nothing |
| `GET /logs-*/_search?expand_wildcards=all` | searches `logs-1` | a 400; add `ignore_unavailable=true` |

During a rolling upgrade the nodes on 11.x still read `closed`, `hidden` and `none` in the old way. Delete with them after the last node is
upgraded.

## Geohashes

A `geo_point` written as a geohash is now the south-west corner of its cell, as in OpenSearch, not the centre. A geohash of 12
letters moves by up to 2 cm, one of 5 letters by up to 3.5 km. Documents that are there keep the old point until they are
written again:

```bash
curl -X POST "http://<host>:9200/places/_update_by_query?conflicts=proceed"
```

## Values that are refused

As in OpenSearch, a `geo_point` refuses a geohash with capital letters, and a `null` in a list of points. The answer
[names the reason](../../guides/mappings/#one-bad-value) in `caused_by`. To keep such documents without the value, set `ignore_malformed`.

A document whose sub-fields and copies take more than 32 MiB and 4 times its own size is refused too: one text of 1 MB can have about
35 sub-fields.

## Query strings

| `query_string` | 11.x | 12.0 |
|---|---|---|
| `*` with `fields: ["user"]` | every document, score 1 | the documents with a `user`, scored with its `^boost` |
| `+dog` with `minimum_should_match: 1` | the documents with `dog` | nothing: no clause is optional |

For every document, write `*:*`.

## `norms` and `store`

| Mapping | 11.x | 12.0 |
|---|---|---|
| `"norms": false` on a `text` field | no effect | the length of the text does not count: other scores, the same documents |
| `norms` on a number, date, `boolean`, `ip` or another type without words | no effect | a 400: `unknown parameter [norms]` |
| an update that turns `norms` on, or changes `store` | taken | a 400: `Cannot update parameter [norms]` |

Indices that exist open as before, and `norms: false` counts in them at once. Take `norms` out of index templates that set it on fields without words:
an index can no longer be created from them.
