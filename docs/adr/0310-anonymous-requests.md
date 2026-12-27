# 0310. Requests without credentials

Status: accepted. Spec §6 (Security). Builds on ADR 0172.

## Context

Some data is for everyone who can reach the node: a status page, a public dashboard. OpenSearch has `http.anonymous_auth_enabled` in
`config.yml` for it. Edgewit refused to start with it.

## Decision

As OpenSearch 3.10.1 answers the same requests with the same file:

- **With `anonymous_auth_enabled: true`,** a request without an `Authorization` header runs as the user `opendistro_security_anonymous` with the
  backend role `opendistro_security_anonymous_backendrole`. What it may do is what a role mapping gives that backend role: without one,
  every request gets a 403.
- **`auth_type=anonymous` in the URL** asks for the same, as Dashboards does; another value asks not to be anonymous. The parameter is taken out of
  the request. Without the setting, it is a parameter like any other that no API knows.
- **All domains are tried first.** A domain with `challenge: true` does not ask such a request for credentials.
- **A wrong password is never anonymous,** and counts as a failed login. A wrong API key is not either.
- **A refused token is no credentials,** as in the plugin: in a header of its own, or with `auth_type=anonymous`, the request runs as anonymous. In
  `Authorization` alone it is a 401.
- Directories of `authz` are not asked for more roles.

## Consequences

- Nobody gets anything by turning the setting on alone: the role mapping is the second step.
- A client whose token has expired in a header of its own gets the answers of an anonymous user, not a 401.
