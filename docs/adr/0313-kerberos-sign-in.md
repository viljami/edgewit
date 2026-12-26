# 0313. Users who sign in with Kerberos

Status: accepted. Spec §6 (Security). Builds on ADR 0172.

## Context

In a company with Active Directory or MIT Kerberos, people are signed in on their computers, and browsers and tools send a ticket instead of a password
(SPNEGO, the scheme `Negotiate`). OpenSearch takes it with the authenticator `kerberos` of `config.yml`. Edgewit refused to start with it.

## Options

1. **The system's GSS-API library** (MIT Kerberos in C). It would bring C code, shared libraries and `unsafe` into an image that has none.
2. **A Rust crate for all of Kerberos.** `sspi` is widely used, and brings a client, NTLM, smart cards and their dependencies along. `krb5` does what is needed, and
   is weeks old, with 37,000 lines from one author. Whoever reads tickets decides who is signed in, so its code must be read.
3. **The service side alone, in `edgewit-security`.** A service only opens a ticket with its own key and compares what is in it. That is about 700 lines, and it uses the DER
   reader and `ring`, which are there. Only AES itself is new: the crate `aes` of RustCrypto.

## Decision

Option 3, with OpenSearch's behavior:

- **`kerberos` with the backend `noop`** signs in the user in the ticket, as `ann`, or as `ann@EXAMPLE.COM` with `strip_realm_from_principal: false`. It has no backend
  roles: role mappings name the user, or `authz` with a directory finds the groups (ADR 0192). `krb_debug` has no effect: the log says why a ticket is refused at the level `debug`.
- **`security.kerberos.acceptor_principal` and `security.kerberos.acceptor_keytab_filepath`** name the service and its keytab. They are the plugin's
  `plugins.security.kerberos.*`, whose names work as environment variables too. Edgewit never calls the Kerberos server, so it needs no `krb5.conf`.
- **A request without a good ticket** gets a 401 with `WWW-Authenticate: Negotiate`, unless the domain has `challenge: false`.
- **A ticket counts** if a key of the keytab opens it, its sender has the key inside it, both name the same user, its time has come and has not passed, and the sender's
  clock differs by at most 5 minutes. A token is good once: its fingerprint is kept until it is too old anyway.
- **AES only:** the encryption types 17 to 20 (RFC 3962, RFC 8009). RC4 and DES are broken; keys of those types in a keytab are left out.

The code was tested with the messages of MIT Kerberos's own tests and of RFC 8009, and by hand with curl and the tickets of an MIT Kerberos server, side by side with OpenSearch 3.10.1.

## Consequences

- A `kerberos` domain without both settings, or with a keytab that has no AES key of the service, stops the start. OpenSearch starts, and signs nobody in.
- Refused tickets do not count as failed logins (ADR 0032).
- **With `strip_realm_from_principal`, users of the same name in two realms are one user,** as in OpenSearch. Where the realm trusts others, turn it off.
- A ticket that came through other realms counts only if the Kerberos server checked them (RFC 4120 §2.7).
- `@`, `/` and `\` inside a part of a name get a backslash. OpenSearch cuts such a name at the first `@`.
- As in OpenSearch, the answer does not prove the service's identity to the client; HTTPS does that. The groups that Active Directory puts into tickets are not read.
- Each node remembers the tokens it saw itself, as OpenSearch's nodes do.
