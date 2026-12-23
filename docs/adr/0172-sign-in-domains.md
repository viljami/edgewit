# 0172. Sign-in domains, and JSON Web Tokens

Status: accepted. Spec §6 (Security). Milestone 1 of single sign-on. Builds on ADR 0032 and ADR 0089.

## Context

Users signed in with a password of an internal user or an API key. Companies that already have an identity provider want
its users, and so do proxies and services that hold a token of it. OpenSearch's security plugin
[configures this](https://docs.opensearch.org/latest/security/configuration/configuration/) in `config.yml`, next to the
files Edgewit already reads.

## Decision

- **`config.yml` in `security.config_dir`, in OpenSearch's format,** says how users sign in: the domains of
  `config.dynamic.authc`, tried in their `order`. Without the file, HTTP Basic with internal users, as before. It is read at every
  start, also with `security.source = "api"`: it is a setting of the node, like the certificate, and is never written to the
  data directory. `${env.NAME}` and `${envbase64.NAME}` (with `:-default`) keep secrets out of it.
- **What Edgewit does not have is refused** at the start with the domain's name: a domain that is on with another
  authenticator, `http.anonymous_auth_enabled`, `http.xff.enabled` and `disable_rest_auth`. A domain that is off may say anything, so the file
  that OpenSearch ships works. Sections that Edgewit has settings of its own for (`kibana`, `api_tokens`) log a warning.
- **The search for a user is the plugin's:** the first domain that takes the request's credentials wins; one with `challenge: true` whose
  credentials are missing answers 401 at once and asks for them. API keys come before all domains.
- **`jwt` with the backend `noop`** has the plugin's settings: `signing_key` (one or more; PEM public keys or a secret in
  base64), `jwt_header`, `jwt_url_parameter`, `subject_key`, `roles_key` (a path when it is a list), `required_audience`, `required_issuer` and
  `jwt_clock_skew_tolerance_seconds` (30). The claims become attributes, `attr.jwt.<claim>`, for index patterns and
  document-level security. The answers were compared with OpenSearch 3.10.1's for the same tokens.
- **Signatures are checked with ring,** which is in the tree: HS256, HS384, HS512, RS256, RS384, RS512, PS256, PS384, PS512,
  ES256 and ES384. A key checks only algorithms of its own kind, so nobody can sign with a public key as if it were a
  secret. A `signing_key` without PEM lines that is DER or PEM inside, but no key that can be used (P-521, Ed25519, a certificate), is
  refused at the start: as a secret, it would let everyone who has the public key sign in as anybody.
- **A token is checked on every request.** It takes a fraction of a millisecond, and an expired one stops working at once.
- **A refused token does not count for the lockout** (ADR 0170). A signature cannot be guessed, and Dashboards sends the tokens of
  many users from one address.
- **A token in the URL or in a header of its own is taken out of the request** before anything logs or forwards it.

## Consequences

- **Breaking:** a `config.yml` that lay in `security.config_dir` had no effect. Now it says who may sign in, and a part that Edgewit
  does not have stops the start.
- P-521 keys (ES512) are refused at the start: ring has no P-521.
- A claim that is a list or an object is no user name. OpenSearch takes its Java text.
- An internal user is still needed for the first start: the way in when the identity provider is away.
- LDAP, OpenID Connect and SAML follow as further kinds of domains.
