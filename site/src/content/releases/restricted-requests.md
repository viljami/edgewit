---
version: 15.1.0
---

Users whose roles hide documents or fields can use [point in time, `_reindex` and `_delete_by_query`](../../guides/users-and-roles/#document--and-field-level-security), each limited to
what they can read. To search or free a point in time, a user needs the permission on its indices, not on every index. A `GET` or `_mget` by a user with a `dls` role reads the
document as the last refresh left it; it showed the newest version of a document that had just left the user's documents. `_delete_by_query` and `_update_by_query`
leave a document written since the last refresh alone and report a version conflict, as OpenSearch does; `_delete_by_query` deleted the new version before
