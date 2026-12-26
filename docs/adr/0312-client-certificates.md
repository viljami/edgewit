# 0312. Users whom a client certificate signs in

Status: accepted. Spec §6 (Security). Builds on ADR 0021, ADR 0172 and ADR 0311.

## Context

Machines often have a certificate rather than a password: services in a mesh, devices, log shippers. OpenSearch signs them in with the authenticator
`clientcert` of `config.yml`. Edgewit refused to start with it, and its HTTPS never asked a client for a certificate.

## Decision

- **`tls.client_ca_file`** names the authorities whose client certificates count, in PEM. With it, HTTPS asks clients for a certificate. One of another
  authority, or an expired one, ends the handshake. **`tls.client_auth`** is `optional`, as OpenSearch's default, or `required`: then nobody gets
  in without a certificate, health checks included.
- **`clientcert` with the backend `noop`** signs in the user that the certificate names. The name is the whole subject, `CN=ann,OU=dev,O=Example`, or
  what `username_attribute` picks: a type in the subject (`cn`), or a subject alternative name with a pattern (`san:rfc822name:*@example.com`). A
  certificate without it goes by its whole subject. `roles_attribute` picks backend roles in the same way, all values of them. `skip_users` lists patterns
  of whole subjects that this domain leaves to the next one.
- **The subject is written as OpenSearch writes it,** so that role mappings carry over: the most specific part first, Java's names for the types, a backslash before
  characters that have a meaning in a name.
- **`authinfo`** says in `principal` and `peer_certificates` what the client showed, whichever way it signed in.
- **No new dependency.** rustls checks the certificate; the names in it are read with the small DER reader that already reads public keys.

The names of OpenSearch 3.10.1, and those of the Java it runs on, are the expected ones in the tests.

## Consequences

- A `clientcert` domain without `tls.client_ca_file` stops the start. So does `san:` with a kind other than `RFC822Name`, `DNSName`,
  `UniformResourceIdentifier` and `IPAddress`, or with `?` or a regular expression in the pattern. OpenSearch ignores such a setting and names users by their whole subject.
- **A name that starts with `token:` or `plugin:` is refused,** as from a proxy (ADR 0311). OpenSearch takes it from a certificate.
- Backend roles come in the order of the certificate. OpenSearch has them in no order.
- A subject wrapped in quotes keeps them; OpenSearch loses them.
- Revocation lists are not read (`plugins.security.ssl.http.crl.*`): to lock a certificate out before it expires, list it in `skip_users` or change the authority.
- A proxy that ends TLS in front of Edgewit shows its own certificate. Use a `proxy` domain there.
