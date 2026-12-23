# 0032. Users, roles and permissions as OpenSearch's security plugin has them

Status: accepted. Spec §6 (Security), §9 M19.

## Context

Edgewit's only access control is one token (ADR 0010): whoever holds it can read and change every index. A Raspberry
Pi that several people or services write to needs more: a log shipper that may only append to `logs-*`, a Grafana that
may only read, an operator who manages everything. Edgewit follows OpenSearch, and OpenSearch's answer is its security
plugin: internal users, roles, role mappings and action groups, in YAML files that `securityadmin.sh` loads into a
security index, plus a REST API under `/_plugins/_security/`. Tools that manage OpenSearch users (Dashboards' Security
page, Terraform's OpenSearch provider, scripts written against the API) expect that API and its answers.

Edgewit has to run with one process on 4K, 16K and 64K-page kernels, keep its image small, and add no dependency that
ships OpenSSL or a JVM.

## Decision

**A new crate, `edgewit-security`, holds the model and every rule; `crates/edgewit::security` is its HTTP side.**
The crate parses the four files, expands action groups, compiles a user's privileges, checks passwords, and answers
the REST API's resources as plain values, so all of it is unit-tested without a server. The server module
authenticates, classifies requests, filters bodies and stores the configuration. `security.enabled` (default `false`)
chooses it; with it off, the token works exactly as before.

**OpenSearch's model, unchanged.**

- The files are OpenSearch's (`_meta: {type, config_version: 2}`), with its fields (`hash`, `reserved`, `hidden`,
  `static`, `backend_roles`, `attributes`, `opendistro_security_roles`, `cluster_permissions`, `index_permissions`,
  `allowed_actions`, `users`, `backend_roles`, `hosts`, `and_backend_roles`). An unknown field stops startup.
- The built-in (static) roles and action groups are OpenSearch's own files (`static_roles.yml`,
  `static_action_groups.yml`, Apache-2.0), shipped in the crate. They cannot be redefined, changed or deleted.
- Patterns: `*` and `?` wildcards and `/regex/`, as `WildcardMatcher`. Index patterns take `${user.name}`,
  `${user_name}`, `${user.roles}` and `${attr.internal.<name>}`; a value with a wildcard, or a variable without a
  value, makes the pattern match nothing, and in a `/regex/` a value stands for its own characters, so a user name cannot widen
  a grant.
- Roles come from `roles_mapping` (users, backend roles, client address, `and_backend_roles`) and from the user's own
  `opendistro_security_roles`.
- Each endpoint needs the transport action OpenSearch's REST endpoint runs (`action::classify`): `GET /logs/_search`
  needs `indices:data/read/search` on `logs`, `PUT /_cluster/settings` needs `cluster:admin/settings/update`, and so on.
  Index expressions are resolved against the catalog: every index a wildcard reaches must be allowed, or the request
  is refused, as OpenSearch refuses it without `do_not_fail_on_forbidden`; a wildcard that reaches nothing must lie
  inside a granted pattern; an alias needs either the alias or every index behind it; and a missing index needs
  `indices:admin/create` too when the request creates it.
- The 401 and 403 are OpenSearch's, word for word (`security_exception`,
  `no permissions for [...] and User [name=..., backend_roles=[...], requestedTenant=null]`).
- `_bulk`, `_mget` and `_msearch` need their cluster action (`indices:data/write/bulk`, `indices:data/read/mget`,
  `indices:data/read/msearch`, in `cluster_composite_ops`) and then each item its index action. A refused item is
  removed from the body before the handler runs and its 403 is put back in its place in the answer, so the other items
  run, as OpenSearch answers. `_reindex` checks the source (read) and destination (write) and `_aliases` each action.
- The REST API answers as OpenSearch's: the same paths, status words (`CREATED`, `OK`, `FORBIDDEN`, …), messages,
  `invalid_keys` and `Wrong datatype` errors, PATCH with `add`, `replace` and `remove`. Hashes are returned as `""`.
  Access needs a role in `security.restapi_roles_enabled` or `restapi:admin/<resource>`; hidden and reserved entries
  only the latter.

**Fail closed.** A path `classify` does not know needs `cluster:admin/edgewit/unclassified`, which only `*` grants;
a test walks every documented route and fails if one is unclassified. `dls`, `fls` and `masked_fields` were refused
at load and in the API, because ignoring them would show what a role is meant to hide, until ADR 0040 implemented
them.

**Where the configuration lives.** `security.source = "api"` (default) keeps it in `data_dir/_security/config.json`
(directory `0700`, written atomically, hashes only), changed through the REST API and seeded on the first start from
`security.config_dir` and `EDGEWIT_INITIAL_ADMIN_PASSWORD`, as OpenSearch seeds its security index from its files and
`OPENSEARCH_INITIAL_ADMIN_PASSWORD`. `source = "files"` reads the YAML at every start; the REST API then only reads.
The initial `admin` is not reserved: Edgewit has no admin certificate that could change a reserved user later.

**Passwords.** bcrypt, 12 rounds, as OpenSearch hashes them (`$2a$`, `$2b$` and `$2y$` accepted). An unknown user is
checked against a decoy hash, so it takes as long as a wrong password. A successful login is cached for 60 minutes
under a salted SHA-256 of the user, password and client address (at most 10,000 entries, cleared by any change). At
most two bcrypt checks run at once, so a burst of wrong passwords cannot take every core. New passwords pass
OpenSearch's policy: zxcvbn's score (`security.password_strength`, default `strong`), an optional minimum length,
at most 100 bytes, and not similar to the user name. Failed logins are logged at `warn` with the user name (escaped)
and client address, never the password.

**Clusters.** Every node checks its own requests, so a cluster needs the same configuration on every node:
`source = "files"` with the same files, and `transport.tls.*`, so nodes authenticate each other with certificates and
a user's password never opens the transport. A REST API that changes a cluster's configuration needs it replicated in
the cluster state, which is later work.

## Not done, and refused rather than ignored

Document- and field-level security and masked fields (refused), Dashboards tenants (`tenant_permissions` were kept but
granted nothing; since added, ADR 0091), LDAP, OIDC, SAML, JWT and client certificates for users, API keys (since added, ADR 0089), audit logging, the
`securityconfig`, `allowlist`, `nodesdn`, `ssl` and `cache` endpoints, and `do_not_fail_on_forbidden`.

## Consequences

- Roles, mappings and action groups written for OpenSearch work on Edgewit, and clients that only speak Basic
  (Grafana, Fluent Bit, Vector) keep working.
- `GET /`, `GET /_cluster/health` and `/_plugins/_security/health` stay open for health checks, as with the token. Real
  OpenSearch asks for credentials on the first two.
- A body with per-item checks is read whole before the handler runs; `limits.max_body_bytes` bounds it.
- A first login costs about a quarter of a second of one core on a Raspberry Pi 5; later requests hit the cache.
- New dependencies, all pure Rust and already common: `bcrypt`, `zxcvbn` (no default features), `serde-saphyr` for the
  YAML, and `ring` and `subtle`, which the tree already has.
