# 0089. API keys

Status: accepted. Spec §6 (Security). Milestone 4 of the security plan of ADR 0076. Builds on ADR 0032 (users and
roles).

## Context

Scripts, pipelines and monitoring agents signed in with an internal user's password: a credential that a person also
uses, that carries all of that user's roles, and that bcrypt has to check (cached for an hour). OpenSearch 3.7 added
API keys to its security plugin for this
(<https://docs.opensearch.org/latest/security/access-control/api-keys/>): long-lived, scoped tokens with their own
permissions, sent as `Authorization: ApiKey <token>`.

## Decision

- **The API**, as the plugin's `ApiTokenAction` answers it: `POST /_plugins/_security/api/apitokens` with `name`,
  `cluster_permissions`, `index_permissions` (`index_pattern`, `allowed_actions`) and `duration_seconds` answers
  `{"id", "token"}`; `GET` lists every key (active, expired and revoked) with `id`, `name`, `iat`, `expires_at`,
  permissions, `revoked_at` and `created_by`; `DELETE …/apitokens/{id}` revokes. Errors are the plugin's, as
  `{"error": …}`: a name outside `[a-zA-Z0-9_-]+` or already taken by a key that is not revoked, a duration that is
  negative, longer than `max_duration_seconds` or missing while a maximum is set (400), more than `max_tokens` keys,
  revoked ones included (429), an unknown field (`[create_api_token_request] unknown field [foo]`), an unknown id on
  revoke (the plugin's 500).
- **Who may manage keys**: a role in `security.restapi_roles_enabled` or `restapi:admin/apitokens`, as for the other
  endpoints of the REST API; anyone else gets the plugin's 403 `User does not have required security API access`.
- **Tokens**: `os_` and 32 bytes from the system's secure generator in unpadded URL-safe base64, shown once. Only the
  standard base64 of the token's SHA-256 is kept, in `<data_dir>/_security/api_tokens.json` (mode 0700 directory,
  written atomically), as the plugin keeps it in its `.opensearch_security_api_tokens` index. A plain SHA-256 is
  enough for 256 random bits: no salt or slow hash is needed, and lookups stay cheap on every request.
- **Signing in**: `Authorization: ApiKey os_…` (scheme in any case) signs in as the user `token:<name>`, without
  backend roles or mapped roles, with exactly the key's permissions; action groups are expanded with the ones in
  force. A key that is unknown, revoked or past `expires_at` is a 401, counted against the client's failed logins like
  a wrong password. Audit events name the user `token:<name>`.
- **What a key may not do**, as in the plugin: call the security REST API (`authinfo` aside), which answers 403
  `API tokens cannot be used to call the Security REST API`, so a key cannot make more keys or change users.
- **Settings**: `security.api_tokens.enabled` (off by default, as in OpenSearch), `max_tokens` (100) and
  `max_duration_seconds` (7776000, 90 days; 0 allows keys that never expire). **Documented divergence:** the plugin
  reads them from `config.yml` (`config.dynamic.api_tokens`), which Edgewit does not have; they are Edgewit settings,
  read at start.
- **Audit**: `API_TOKEN_WRITE` events for each creation and revocation, with the plugin's
  `{"action":"created","token_name":…}` and `{"action":"revoked","token_id":…}` as `audit_compliance_diff_content`.

## Consequences

- A pipeline gets a credential of its own, with only the permissions it needs, that can be revoked without touching
  any user, and that signs in without bcrypt.
- In a cluster a key would sign in only on the node that keeps it, so creating and revoking keys are refused there
  (400) until the security configuration travels with the cluster state; listing works.
- The plugin's protected and system indices have no counterpart in Edgewit (its security configuration is not an
  index), so there is nothing more for a key to be kept out of.
