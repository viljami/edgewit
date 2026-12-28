---
title: Upgrading to 29.0
description: In Edgewit 29.0, two permissions have OpenSearch's names. Change the roles that name the old ones.
---

Edgewit 29.0 asks for two permissions by the names that OpenSearch gives them. Nothing changes on disk, and in a cluster the nodes can be upgraded one by one.

| Request | Permission before | Since 29.0 |
|---|---|---|
| A test message of a notification channel | `cluster:admin/opensearch/notifications/test_message` | `cluster:admin/opensearch/notifications/test_notification` |
| `HEAD /{index}/_alias` | `indices:admin/aliases/exists` | `indices:admin/aliases/get`, as for `GET` |

A role that names an old one gets a 403 for that request. To find such roles:

```sh
curl -u admin 'https://localhost:9200/_plugins/_security/api/roles' | grep -oE 'notifications/test_message|admin/aliases/exists'
```

Add the new name before you upgrade: both releases take any name in a role, so nobody is locked out meanwhile. Roles with
`cluster:admin/opensearch/notifications/*` or the group `manage_aliases` need no change.
