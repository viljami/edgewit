---
title: Upgrading to 10.0
description: Edgewit 10.0 gives the search role a meaning, reads geohashes and expand_wildcards as OpenSearch does, and refuses some values it took. What to check before you upgrade.
---

Four things may need a change:

- [`node.roles` with `search`](#the-search-role) beside another role.
- [Requests with `expand_wildcards`](#wildcards-and-closed-indices), and wildcards that should show closed indices.
- [Points written as geohashes](#geohashes): write them once more.
- [Documents with values that are now refused](#values-that-are-refused).

Nothing changes on disk, and a cluster is upgraded [node by node](../../guides/upgrading-a-cluster/) as before.

## The `search` role

The role now does something, and as in OpenSearch it stands alone. Nodes that do not set `node.roles` need nothing: the default
roles do not include `search`.

| `node.roles` | 9.x | 10.0 |
|---|---|---|
| `search` | the role did nothing | the node holds [copies that only search](../../guides/clustering/#nodes-that-only-search) |
| `data,search` | a data node | does not start |

The second one ends with:

```text
edgewit: invalid config: node.roles (from node.roles) = ["data", "search"]: search role cannot be combined with any other role on a node
```

Remove `search` from the `node.roles` of such a node before you upgrade it.

## Wildcards and closed indices

`logs-1` is open and `logs-2` closed:

| Request | 9.x | 10.0 |
|---|---|---|
| `GET /logs-*`, `/logs-*/_mapping`, `/logs-*/_settings`, `/_resolve/index/logs-*` | both | `logs-1` |
| the same with `expand_wildcards=open,closed` | both | both |
| `DELETE /logs-*?expand_wildcards=closed` | deletes both | deletes `logs-2` |
| `DELETE /logs-*?expand_wildcards=none` | deletes both | deletes nothing |
| `GET /logs-*/_search?expand_wildcards=all` | searches `logs-1` | a 400; add `ignore_unavailable=true` |

During a rolling upgrade the nodes on 9.x still read `closed`, `hidden` and `none` in the old way. Delete with them after the last node is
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
