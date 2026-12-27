---
version: 25.10.0
---

An [allowlist](../../guides/users-and-roles/#answer-only-some-requests) names the only requests that Edgewit answers, whatever a user's roles allow: a device that only takes logs then answers nothing but `_bulk`. It comes from `allowlist.yml` or `/_plugins/_security/api/allowlist`, as in OpenSearch, and applies on every node of a cluster
