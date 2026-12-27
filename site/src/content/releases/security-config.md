---
version: 23.9.0
---

`DELETE /_plugins/_security/api/cache` has every node forget its sign-ins, so a group changed in LDAP counts at once and not after an hour. `GET /_plugins/_security/api/securityconfig` shows how users sign in, with secrets hidden. OpenSearch Dashboards uses both on its Security pages
