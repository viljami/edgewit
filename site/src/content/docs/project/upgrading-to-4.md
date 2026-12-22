---
title: Upgrading to 4.0
description: What Edgewit 4.0 changes to match OpenSearch, and what to check before you move a 3.x node.
---

Edgewit 4.0 changes one behavior to OpenSearch's: the first write creates a missing index. Nothing changes on disk, and
a cluster is upgraded [node by node](../../guides/upgrading-a-cluster/) as before.

A write to an index that does not exist (`_doc`, `_create`, `_update` or an item of a `_bulk`) now creates it, with the
settings, mappings and pipeline of the matching index template. Edgewit 3.x answered 404 `index_not_found_exception`.
A delete still creates nothing.

- **To keep the 404,** for example because a mistyped name must not become an index, set this before or after the
  upgrade:

  ```sh
  curl -X PUT localhost:9200/_cluster/settings -H 'Content-Type: application/json' \
    -d '{"persistent": {"action.auto_create_index": "false"}}'
  ```

- **To allow only some names,** give a list of patterns, such as `"logs-*,-*"`: the first pattern that matches decides,
  and `-` refuses.
- **Check a value you set earlier.** Edgewit 3.x kept `action.auto_create_index` without using it. From 4.0 on it
  decides which indices a write may create.
- **With security on,** the user of such a write also needs the permission `indices:admin/create`, for example through
  the action group `create_index`.
