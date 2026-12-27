---
title: Upgrading to 24.0
description: Edgewit 24.0 shows stored fields, and refuses a few requests and ISM policies that OpenSearch refuses too.
---

Edgewit 24.0 shows the values of [stored fields](../../guides/mappings/#stored-fields). Nothing changes on disk, and no index needs a reindex. A client that also works with OpenSearch needs no change.

## What answers differently

| In a search | 23.x | 24.0 |
|---|---|---|
| `"stored_fields": ["title"]`, where `title` has `"store": true` | hits without it | hits with it under `fields` |
| `"stored_fields": ["author"]`, where `author` is an object | hits | `field [author] isn't a leaf field` |
| `"stored_fields": "_none_"` beside `_source` or `fields` | hits | `` `stored_fields` cannot be disabled if [_source] is requested `` |
| `"sort": ["_shard_doc"]` without a point in time | sorted | `_shard_doc is only supported with point-in-time (PIT). Add a PIT or remove _shard_doc.` |

`stored_fields` in the URL of `_doc` and `_mget` answers the same way. Aggregations over an `unsigned_long` have a text beside each number they work out, such as `"value_as_string": "1.8446744073709552E19"`.

| In an ISM policy | 23.x | 24.0 |
|---|---|---|
| `"actions": null`, also `transitions` and `states` | none | `Failed to parse object: expecting token of type [START_ARRAY] but found [VALUE_NULL]` |
| `"actions": {"delete": {}}`, also `transitions` and `states` | a list of one | the same error |
| `"conditions": null` | none | `Failed to parse object: expecting token of type [START_OBJECT] but found [VALUE_NULL]` |
| `"min_size": "0b"`, also `min_primary_shard_size` and `"min_doc_count": 0` | always met | a 400 that names the condition |
| `"copy_alias": "x"` in `rollover` | `false` | `Failed to parse value [x] as only [true] or [false] are allowed.` |
| `"retry": {"backoff": "zz"}`, or a `retry` without `count` | an exponential backoff, 3 times | a 400 |

Policies that are already saved keep working.

## What to do

- **Policies in scripts:** write `[]` or leave the key out where a script sends `null`.
- **Paging by `_shard_doc`:** open a point in time first. Any other field needs none.
