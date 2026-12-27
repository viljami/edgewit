# 0422: How users sign in changes over the REST API

- Date: 2026-12-27
- Changes: [ADR 0364](0364-sign-in-configuration-and-forgetting-sign-ins.md), [ADR 0172](0172-sign-in-domains.md)

## Context

A new identity provider or a rotated client secret meant a new `config.yml` on every node and a restart of each. OpenSearch takes
`PUT` and `PATCH api/securityconfig` in two cases: with the setting `plugins.security.unsupported.restapi.allow_securityconfig_modification`,
or, with `plugins.security.restapi.admin.enabled`, from a user with the permission `restapi:admin/config/update`. Everybody else gets a 403.

A wrong change can lock everybody out. OpenSearch takes an unknown type of authenticator and an empty `authc`, and then nobody can sign in
until somebody with an administrator's certificate repairs it. Edgewit has no such certificate.

## Decision

- **`PUT api/securityconfig/config` and `PATCH api/securityconfig` need `restapi:admin/config/update`.** `*` does not include it, and a role
  with it can come only from `roles.yml`. So whoever runs the server decides, there is no new setting, and nothing changes for others.
- **A change is tried before it is saved.** Everything that would stop a start stops the change with a 400 that says why: a domain that Edgewit
  does not have, no domain that is on, a certificate, keytab or authority that is missing.
- **It is stored as `_security/sign_in.json`**, the same on every node (ADR 0099), and from then on read instead of `config.yml`. Without
  the file `config.yml` counts again, which is the way back after a mistake that works but lets nobody in.
- **It applies at once.** All that sign-in needs is one value that a request takes as it starts, so no request sees half a change. Every
  remembered sign-in is forgotten.
- **Secrets stay hidden.** What `GET` shows as `**********` may be sent back, and keeps the secret in that place. In a place without one it is
  a 400. So the answer of `GET` is a valid body for `PUT`.
- **Variables (`${env.NAME}`) work as in the file** and are filled in on each node. An answer never tells the value of one.
- **Sections that Edgewit reads from its own settings** (`kibana`, `api_tokens`) or does not read can be left out or sent back as shown. Anything
  else in them is a 400 rather than a change without effect.

## Security

Whoever has `restapi:admin/config/update` decides who anyone is, so they can become an administrator. They can also have the server send the
value of any of its environment variables, or a stored secret, to an address of their choice. The same is true in OpenSearch. The guide says so where it
explains the permission.

## Consequences

- A node whose files differ (a certificate that only some nodes have) keeps the way it had and logs why.
- `config.yml` has no effect after the first change over the API. The start says so in the log.
