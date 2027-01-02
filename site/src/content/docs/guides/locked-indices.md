---
title: Locked indices
description: Keep an index that only grows, or one that only a few roles may change and read, whatever the other roles allow.
---

Roles say what a user may do. Two settings of OpenSearch's security plugin say what even an administrator may not (39.1.0).
Both are read when a node starts, so give every node of a cluster the same ones.

| | [Immutable](#an-index-that-only-grows) | [Protected](#an-index-for-a-few) |
|---|---|---|
| Good for | audit logs, ledgers, measurements that count as evidence | the index of one service on a shared cluster |
| New documents | everybody whose roles allow it | only the roles you name |
| Changing and deleting documents | nobody | only the roles you name |
| Searching | everybody whose roles allow it | the others find nothing |

## An index that only grows

```yaml
# docker-compose.yml
environment:
  plugins.security.compliance.immutable_indices: "ledger-*,security-auditlog-*"
```

The first document with an `_id` stays. Another one with the same `_id` is a `409`, and a deletion is refused:

```json
{"error": {"type": "security_exception", "reason": "Index is immutable"}, "status": 403}
```

So are updates, `_delete_by_query`, `_update_by_query`, changes of aliases, and closing, deleting or restoring the index.
Settings, new fields, `_refresh` and searches work as before. The rule holds for [index policies](../ingestion/#keep-seven-days) and
`data.retention` too: a policy that deletes old indices fails at an immutable one, and says so.

To remove such an index, start the nodes without the setting, delete it, and start them with it again.

## An index for a few

```yaml
environment:
  plugins.security.protected_indices.enabled: "true"
  plugins.security.protected_indices.indices: "payroll-*"
  plugins.security.protected_indices.roles: "payroll_service"
```

Users without the role `payroll_service` get a `403` when they write to `payroll-*`, or change its mapping, settings and
aliases, or close, delete or restore it. Their searches find none of its documents, and a `GET` of one is a `404`. That
holds for `admin` as well, and for requests that reach the index through an alias, `_all` or `*`.

The role itself only needs to exist: what its users may do is still up to their `index_permissions`.

## In the configuration file

```toml
[security.compliance]
immutable_indices = ["ledger-*"]

[security.protected_indices]
enabled = true
indices = ["payroll-*"]
roles = ["payroll_service"]
```
