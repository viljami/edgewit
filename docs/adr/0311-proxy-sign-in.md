# 0311. Users whom a proxy signs in

Status: accepted. Spec §6 (Security). Builds on ADR 0172 and ADR 0310.

## Context

A proxy such as oauth2-proxy, Authelia or an ingress controller signs users in and passes their names on in headers. OpenSearch reads them with the
authenticators `proxy` and `extended-proxy`, and finds the client behind the proxy with `http.xff`. Edgewit refused to start with either.

## Decision

- **`http.xff`** has the plugin's settings: `internalProxies`, a regular expression that the whole address of a proxy matches (by default the private
  networks), and `remoteIpHeader` (`X-Forwarded-For`). When a proxy sends a request, the client is the last address in the header that is no
  proxy. Role mappings by `hosts`, the audit log, `authinfo` and the log see that address. A proxy that names no address gets a 500, in OpenSearch's words.
- **`proxy` with the backend `noop`** reads `user_header`, `roles_header` and `roles_separator` (a regular expression, `,`). `extended-proxy` also makes
  attributes, `attr.proxy.<name>`, of the headers that start with `attr_header_prefix`.
- **Only a known proxy that names a client counts.** From anyone else the headers say nothing, as in OpenSearch. Of a header that comes twice the last
  one counts: a proxy that adds its own behind that of the client is not fooled.
- **The headers are taken out of the request** before anything logs or forwards it, whoever sent them.
- **Names that start with `token:` or `plugin:`** are refused with a 401, from a proxy and in JSON Web Tokens: they are those of API keys and plugins.

OpenSearch 3.10.1's answers to the same headers are the expected ones in the tests.

## Consequences

- A `proxy` domain without `http.xff.enabled` stops the start. OpenSearch starts, and the domain never signs anyone in.
- **The lockout counts the client, not the proxy.** OpenSearch counts the address of the connection, so ten wrong passwords of one user block everyone behind the proxy.
- Values are read as UTF-8. OpenSearch reads Latin-1, so a name like `Jörg` from a proxy that sends UTF-8 comes out garbled there.
- `internalProxies` takes an IPv6 address both as `::1` and as Java writes it, `0:0:0:0:0:0:0:1`. Look-around in it is refused.
- The default trusts all private networks, as OpenSearch does. The guide tells people to name their proxy.
