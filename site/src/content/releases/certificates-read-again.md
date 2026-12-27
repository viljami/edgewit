---
version: 25.4.0
---

[A renewed certificate](../../guides/authentication/#renew-a-certificate) needs no restart: `PUT /_plugins/_security/api/ssl/http/reloadcerts` reads it again, and `GET /_plugins/_security/api/certificates` shows until when each node's is valid
