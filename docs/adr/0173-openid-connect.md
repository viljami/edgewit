# 0173. Keys from the identity provider: OpenID Connect and key sets

Status: accepted. Spec §6 (Security). Milestone 2 of single sign-on. Builds on ADR 0172.

## Context

With `signing_key`, somebody copies the provider's public key into `config.yml`, and again whenever the provider changes it. Keycloak,
Entra ID, Okta and Google change their keys on their own, and publish them. OpenSearch reads them with the authenticator `openid`
(from the provider's discovery document) or with `jwks_uri` (straight from the key set).

## Decision

- **`openid` with the backend `noop`** takes `openid_connect_url`, and both `openid` and `jwt` take `jwks_uri`, which counts more. All else is as
  for `jwt`: the token comes with the request, and no browser is sent anywhere. That is the client's part, such as
  OpenSearch Dashboards.
- **The connection** has the plugin's settings in `openid_connect_idp` (`jwks` for `jwt`): `pemtrustedcas_filepath`, `verify_hostnames`,
  `enable_ssl_client_auth`, `pemcert_filepath`, `pemkey_filepath`, and `idp_request_timeout_ms` (5000). `trust_all` is refused: whoever can answer in
  the provider's place decides who signs in. An address with `http://` works, with a warning in the log.
- **Keys are fetched when a token first needs them,** so Edgewit starts without the provider. They are fetched again when a token names a
  key that is not among them, and when they are an hour old: a key that the provider took back stops working then.
- **At most one request in 5 seconds** goes to a provider, whatever tokens clients send, and requests that wait share its answer.
  The 5 seconds start when a request ends, so a provider that hangs makes users wait once, not one after the other. A client that
  hangs up does not end the request that others wait for. The
  plugin's settings for its cache and its rate limit are accepted and have no effect.
- **While the provider is away, its last keys count.** Nobody is signed out by a restart of the provider. After a restart of
  Edgewit they are gone, and tokens are refused until the provider answers.
- **From a document that came over `https://`, no key set over `http://` is taken.**

## Consequences

- Each node fetches the keys on its own; they are not in the cluster state.
- `signing_key` beside a provider is refused, because the plugin ignores it there without a word.
- In a key set, RSA, P-256 and P-384 keys count. Others are left out, and so are secrets (`oct`).
