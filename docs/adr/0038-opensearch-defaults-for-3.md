# 0038. OpenSearch's defaults for 3.0

Status: accepted and done (2.13 and 3.0).

## Context

Spec §1 makes OpenSearch the source of truth, but three of Edgewit's defaults differ from it:

- OpenSearch's image starts with its security plugin on, refuses to start without `OPENSEARCH_INITIAL_ADMIN_PASSWORD`,
  and is turned off with `DISABLE_SECURITY_PLUGIN=true` or `plugins.security.disabled: true`. Edgewit starts open,
  turns users and roles on with `security.enabled`, and reads its first password from
  `EDGEWIT_INITIAL_ADMIN_PASSWORD`.
- Edgewit also has its own single-token auth (`auth.*`), which OpenSearch does not.
- OpenSearch's default `dynamic` is `true`; Edgewit's is `strict`.

An OpenSearch `docker-compose.yml` with security on therefore started an Edgewit without any. Worse, the image's
entrypoint ran under `sh` (dash), which drops variables whose names are not shell identifiers, so `cluster.name`
and the other dotted variables of ADR 0019 never reached the server in the image.

## Decision

In 2.13, without breaking anything:

- `DISABLE_SECURITY_PLUGIN=true` sets `security.enabled = false`, `plugins.security.disabled` sets its opposite, and
  `OPENSEARCH_INITIAL_ADMIN_PASSWORD` is read when Edgewit's own variable is not set. `EDGEWIT_*` still wins.
- The entrypoint runs under bash, which passes such variables on.
- Startup warns when `security.enabled` is left to its default and when `auth.enabled` is on; creating an index whose
  mappings and templates leave `dynamic` to its default warns that 3.0 changes it.

In 3.0:

- `security.enabled` defaults to `true`. With no user and no initial admin password, startup stops, as OpenSearch's
  does.
- `auth.*` and `EDGEWIT_AUTH_TOKEN` are removed.
- `GET /` and `GET /_cluster/health` need credentials like every other endpoint, as OpenSearch's do with anonymous
  access off (its default); `/_plugins/_security/health` stays open.
- `dynamic` defaults to `true` for new indices; existing indices keep theirs. As in OpenSearch, `GET` shows
  `dynamic` only when the index was given it, and a dynamic string's `keyword` subfield shows `ignore_above: 256`.
- The 2.13 upgrade warnings go. An `[auth]` table, `EDGEWIT_AUTH_TOKEN` or `EDGEWIT_AUTH__*` stops startup with an
  error that points to the upgrade guide, rather than being ignored, so nobody believes a token still guards the node.

## Consequences

- A 2.x node can be moved to the 3.0 behavior before the upgrade, and its warnings say how.
- Edgewit's own variables stay, so existing 2.x deployments keep working until they upgrade.
- Upgrading to 3.0 is a breaking change for a node that ran open or with the token: it needs an initial admin
  password (or `DISABLE_SECURITY_PLUGIN=true`), and health checks need credentials (a user with `cluster_monitor`, or
  the open `/_plugins/_security/health`). The guide "Upgrading to 3.0" lists every step.
- Tests that start a server for anything but security turn it off explicitly.
