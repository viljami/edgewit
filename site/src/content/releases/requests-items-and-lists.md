---
version: 39.2.0
---

[Revoked client certificates](../../guides/more-ways-to-sign-in/#revoked-certificates) are turned away, by lists that are read again when they change. [Single requests of the security API](../../guides/users-and-roles/#switch-off-single-requests) can be switched off for a role (`plugins.security.restapi.endpoints_disabled.*`), and `resolve_bulk_requests` records [each operation of a `_bulk`](../../guides/audit-logs/#choose-what-is-recorded) in the audit log. Several refused operations on one shard are now one event without it
