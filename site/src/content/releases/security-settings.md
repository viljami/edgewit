---
version: 25.10.0
---

How users sign in and how Dashboards uses tenants can change without a restart, on every node of a cluster at once. The "Dashboards multi-tenancy" page of Dashboards saves with `PUT /_plugins/_security/api/tenancy/config`, and a user with `restapi:admin/config/update` [changes the sign-in configuration](../../guides/single-sign-on/#change-it-over-the-rest-api) over `/_plugins/_security/api/securityconfig`: a new provider or a new secret then needs no new file. A change with which nobody could sign in is refused
