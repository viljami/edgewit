---
title: Upgrading to 3.0
description: What Edgewit 3.0 changes to match OpenSearch's defaults, and how to move a 2.x node.
---

Edgewit 3.0 changes its defaults in three places so that Edgewit starts the way OpenSearch does. All three are
breaking changes. Edgewit 2.13 already reads OpenSearch's names for the new settings, so you can move a node while it
still runs 2.x and then upgrade without surprises.

## Security is on by default

OpenSearch's image starts with its security plugin on and will not start without `OPENSEARCH_INITIAL_ADMIN_PASSWORD`.
Edgewit 3.0 does the same: users and roles (see [Users and roles](../../guides/users-and-roles/)) are on unless you
turn them off, and a node with no user stops at startup with an error that says what to set.

- **To keep users and roles,** set the first admin's password, with OpenSearch's name or Edgewit's own
  (`EDGEWIT_INITIAL_ADMIN_PASSWORD`). It is read only while there is no user yet:

  ```sh
  docker run -d -p 9200:9200 -v edgewit-data:/data \
    -e OPENSEARCH_INITIAL_ADMIN_PASSWORD='changeme-Correct-Horse-7' \
    ghcr.io/viljami/edgewit:latest
  ```

- **To run without security,** say so, as you would for OpenSearch: `DISABLE_SECURITY_PLUGIN=true`,
  `plugins.security.disabled=true`, or `security.enabled = false` in the config file. On an address other machines
  can reach, Edgewit then warns at startup that anyone who can reach it can read and change every index.

With security on, `GET /` and `GET /_cluster/health` need credentials, as in OpenSearch. A health check that probes
them needs a user whose roles grant `cluster:monitor/main` and `cluster:monitor/health`, for example through the
built-in action group `cluster_monitor` or the role `readall_and_monitor`. A check that only needs to know the node
is up can use `/_plugins/_security/health`, which stays open.

## The token is removed

`auth.*` and `EDGEWIT_AUTH_TOKEN`, Edgewit's own single-token auth, are gone; OpenSearch has nothing like them. A
config file with an `[auth]` table, or a container with `EDGEWIT_AUTH_TOKEN` or any `EDGEWIT_AUTH__*` variable, stops
at startup with an error that points here, so nobody believes a token still guards the node.

Move to users and roles: set the initial admin password as above, and point clients at the user `admin`, or better,
at a user with only the permissions it needs. Clients that sent the token as a Basic password (Grafana, Fluent Bit,
Vector) send that user's name and password instead. The example [sidecar](../../guides/ingestion/#an-example-the-sidecar) reads
`EDGEWIT_USERNAME` and `EDGEWIT_PASSWORD` (or `EDGEWIT_PASSWORD_FILE`) in place of its old token variables.

## `dynamic` defaults to `true`

OpenSearch maps a field it has not seen before; Edgewit 2.x refused the document (`dynamic: strict`). In 3.0, an
index created without `dynamic` in its mappings or templates gets OpenSearch's `true`, and a new string field gets
a `keyword` subfield with `ignore_above: 256`, as in OpenSearch. `GET /{index}/_mapping` shows `dynamic` only when
the index was given it, as OpenSearch does.

Indices that already exist keep the setting they were created with, so a 2.x index stays `strict`. To keep refusing
unknown fields in new indices, set it when you create the index:

```json
{ "mappings": { "dynamic": "strict", "properties": { "message": { "type": "text" } } } }
```

or in an index template.
