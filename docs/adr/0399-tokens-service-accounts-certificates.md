# 0399: Tokens on behalf of a user, service accounts, and certificates read again

- Date: 2026-12-27
- Changes: [ADR 0021](0021-tls.md), [ADR 0022](0022-clustering.md), [ADR 0364](0364-sign-in-configuration-and-forgetting-sign-ins.md)

## Context

The security plugin has requests that Edgewit answered with "no handler found": tokens with which a service acts for a user,
accounts for services, `whoami`, `sslinfo` and `tenantinfo`, and the certificates of the nodes. A renewed certificate took a
restart.

## Decision

- **`POST api/generateonbehalfoftoken` gives a JSON Web Token** with the plugin's claims, signed with HMAC-SHA-512, for five
  minutes by default and ten at most. `on_behalf_of` in `config.yml` turns it on: `signing_key` (at least 512 bits, Base64) and
  `encryption_key`, which hides the roles in the token from the service. The keys can come from the environment
  (`${env.NAME}`). A token of a node of OpenSearch with the same keys and cluster name works here, and the other way around.
- **A token holds the user's roles** at the time it was made. What these roles allow is looked up at each request, so a role
  that changes changes what the token may do. A token cannot be revoked; it ends after its minutes.
- **A token makes nothing that outlives it:** no other token and no new password, as in the plugin, and no API key.
- **A service account is an internal user** with the attributes `service: "true"` and `enabled: "true"`. It cannot be given a
  password. `POST api/internalusers/{name}/authtoken` makes a random one, shows it once and ends the one before.
- **Certificates are read again on request.** `PUT api/ssl/{http,transport}/reloadcerts` reads the files of `tls.*` or
  `transport.tls.*` on the node that is asked. New connections get the new certificate, open ones go on. As in the plugin the
  new one must be valid now and have the subject, the issuer and the alternative names of the old one. Otherwise nothing changes.
- **`GET api/certificates` asks every node** the way `_nodes/stats` does. Both need a `restapi:admin/ssl/certs/…` permission
  that `*` does not include.
- **`whoami` and `sslinfo` describe the connection** and `tenantinfo` the indices of tenants, for the user of the Dashboards
  server only.
- `api/user` is `api/internalusers` under its older name. `_upgrade_check` finds nothing to upgrade, because the built-in roles
  come with each version of Edgewit.

## Differences that stay

- The body for a token must be an object of the plugin's three keys, spelled as they are, with texts and a number. The plugin
  fails with a 500 on some others and passes over a key in other letters.
- A certificate that cannot take the place of the old one is a 400 with the reason; the plugin answers 500 without it.
- `not_before` in `api/certificates` is the first day of a certificate; the plugin shows the last.
- The password of a service account has 32 letters and digits, the plugin's 8 to 16.
- `is_admin` in `whoami` is always false: nobody is an administrator by a certificate alone.
- The authorities (`ca_file`, `client_ca_file`) are read at the start only, and `sslinfo` names `rustls` instead of `JDK`.
- `api/allowlist`, `api/nodesdn`, and changes of `api/securityconfig` are not there.

## Consequences

- The certificates of a cluster are renewed node by node, each asked at its own address.
- Older nodes in a cluster do not know the tokens nor `api/certificates` until they are upgraded.
