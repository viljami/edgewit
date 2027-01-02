# 0364. The sign-in configuration in the REST API, and forgetting sign-ins

Status: accepted. Spec §6 (security). Amends ADR 0032, ADR 0172 and ADR 0192.

## Context

OpenSearch Dashboards shows how users sign in on its "Authentication" page, from `GET /_plugins/_security/api/securityconfig`, and has a "Purge cache"
button for `DELETE /_plugins/_security/api/cache`. Edgewit answered both with "no handler found". The second one matters without Dashboards too: an answer of a
directory counts for an hour, so a user whose group was taken away kept its roles that long, or until a restart.

## Decision

- **`GET api/securityconfig`** shows `config.dynamic` of `config.yml` with OpenSearch's defaults for what the file leaves out, and HTTP Basic with internal
  users without a file. `kibana` and `api_tokens` show Edgewit's own settings, `security.dashboards.*` and `security.api_tokens.*`; sections that Edgewit does not
  read show the defaults that are in force.
- **`PATCH api/securityconfig` and `PUT api/securityconfig/config`** are a 403 `Access denied`, as in OpenSearch without
  `plugins.security.unsupported.restapi.allow_securityconfig_modification`.
- **`DELETE api/cache`** forgets the passwords that were found right and the roles that directories gave, on every node. The next request of a user asks
  again. In a cluster it travels as a small file beside the stored security files (ADR 0099), and the answer comes once every node has it.
- **`DELETE api/cache/user/{name}`** forgets everyone too: the others only sign in again.
- All of them need REST API access, or `restapi:admin/config` and `restapi:admin/cache`.

## Consequences

- Divergence: secrets (passwords, signing, encryption and private keys) are shown as `**********`. OpenSearch shows them to every user with REST API access.
  Variables such as `${env.NAME}` are shown as they are in the file.
- Nodes of an older version do not forget during a rolling upgrade. With an older cluster manager the answer is a 500 that says so.
- `api/allowlist`, `api/nodesdn`, `api/ssl/*`, `api/migrate` and `api/validate` stay out: OpenSearch refuses or hides them unless a super admin with a client
  certificate asks. (All are answered now: ADR 0420, 0474, 0399 and 0516.)
