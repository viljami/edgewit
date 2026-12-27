# 0361. Every endpoint has a permission of its own

Status: accepted. Spec §6 (security). Amends ADR 0032.

## Context

A path that the permission table does not know needs `cluster:admin/edgewit/unclassified`. ADR 0032 meant that for roles with every permission, but
`cluster:*`, and so the action group `cluster_all`, covers it too. `/_all/…` was such a path: the table took it for an endpoint because it starts
with `_`. A user with `cluster_all` and no permission on any index could search `/_all/_search` and delete every index with
`DELETE /_all`. `GET /_settings` had no entry either and showed every index's settings to such a user.

## Decision

- `_all` is an index expression everywhere in the path, and needs the permission of the endpoint on every index.
- `/_settings` needs `indices:monitor/settings/get` to read and `indices:admin/settings/update` to change, on every index.
- A test asks the permission table for every endpoint of the API description, with a name, `_all` and `*` as the index. An endpoint without an entry
  fails it.

## Consequences

- A role that relied on `cluster_all` to reach `/_all/…` or `/_settings` now gets a 403, as in OpenSearch, and needs a permission on the indices.
- A user with permissions on every index can use `/_all/_search`, which was a 403 without `cluster_all`.
