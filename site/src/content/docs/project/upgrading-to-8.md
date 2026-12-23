---
title: Upgrading to 8.0
description: Edgewit 8.0 refuses documents and mappings that use a metadata name such as _id, and how to find them before you upgrade.
---

Edgewit 8.0 refuses ten field names that OpenSearch keeps for itself. Nothing changes on disk, nothing has to be
reindexed, and a cluster is upgraded [node by node](../../guides/upgrading-a-cluster/) as before.

## Refused names

`_id`, `_index`, `_source`, `_routing`, `_version`, `_seq_no`, `_ignored`, `_field_names`, `_nested_path` and
`_data_stream_timestamp`, at the root of a document or a mapping:

| Request | 7.x | 8.0 |
|---|---|---|
| `{"_id": "7", "name": "kirk"}` as a document | mapped a field `_id` | 400, `Field [_id] is a metadata field and cannot be added inside a document` |
| `{"_id": {"type": "keyword"}}` in a mapping or a template | mapped it | 400, `Field [_id] is defined more than once` |
| `{"user": {"_id": "7"}}` | mapped `user._id` | the same |

In a `_bulk`, only the item with such a name fails.

## Find them first

A name in use shows in the mappings:

```sh
curl -s 'localhost:9200/_mapping' | grep -oE '"(_id|_index|_source|_routing|_version|_seq_no|_ignored)"'
```

No output means that there is nothing to do. Otherwise, set the id and the routing in the request, where they belong:

```sh
curl -X PUT 'localhost:9200/people/_doc/7' -H 'Content-Type: application/json' -d '{"name": "kirk"}'
```

Documents that already have such a field stay as they are, in `_source` too.
