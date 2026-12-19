---
title: Upgrading to 3.0
description: What Edgewit 3.0 changes to match OpenSearch's defaults, and how to move a 2.x node before upgrading.
---

Edgewit 3.0 changes its defaults in three places so that Edgewit starts the way OpenSearch does. Edgewit 2.13 already reads
OpenSearch's names for the new settings and warns at startup about each change that will affect you, so you can
move a node while it still runs 2.x and upgrade without surprises.

## Security is on by default

OpenSearch's image starts with its security plugin on and will not start without `OPENSEARCH_INITIAL_ADMIN_PASSWORD`.
From 3.0 Edgewit does the same: users and roles (see [Users and roles](../../guides/users-and-roles/)) are on unless
you turn them off.

- **To keep users and roles,** set the first admin's password. On 2.13 you can already use OpenSearch's names:

  ```sh
  docker run -d -p 9200:9200 -v edgewit-data:/data \
    -e plugins.security.disabled=false \
    -e OPENSEARCH_INITIAL_ADMIN_PASSWORD='changeme-Correct-Horse-7' \
    ghcr.io/viljami/edgewit:2.13.0
  ```

- **To keep security off,** say so, as you would for OpenSearch: `DISABLE_SECURITY_PLUGIN=true`,
  `plugins.security.disabled=true`, or `security.enabled = false` in the config file.

With security on, 3.0 also asks for credentials on `GET /` and `GET /_cluster/health`, as OpenSearch does; health
checks that probe them need a user (any user may read them), or can use `/_plugins/_security/health`, which stays
open.

Either way, the 2.13 startup warning `security is off by default until Edgewit 3.0` goes away once the choice is
explicit.

## The token is removed

`auth.*` and `EDGEWIT_AUTH_TOKEN`, Edgewit's own single-token auth, are removed in 3.0; OpenSearch has nothing like
them. Move to users and roles: set `OPENSEARCH_INITIAL_ADMIN_PASSWORD` (or `EDGEWIT_INITIAL_ADMIN_PASSWORD`), turn
security on, and point clients at the user `admin`, or better, at a user with only the permissions it needs. Clients
that sent the token as a Basic password send that user's name and password instead. On 2.13, a node with
`auth.enabled = true` warns at startup.

## `dynamic` defaults to `true`

OpenSearch maps a field it has not seen before; Edgewit 2.x refuses the document (`dynamic: strict`). In 3.0, an
index created without `dynamic` in its mappings or templates gets OpenSearch's `true`. Indices that already exist
keep the setting they were created with. To keep refusing unknown fields, set it when you create the index:

```json
{ "mappings": { "dynamic": "strict", "properties": { "message": { "type": "text" } } } }
```

or in an index template. On 2.13, creating an index that leaves `dynamic` to the default logs a warning naming it.
