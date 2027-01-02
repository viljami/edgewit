# 0420: Only some requests are answered

- Date: 2026-12-27
- Changes: [ADR 0364](0364-sign-in-configuration-and-forgetting-sign-ins.md), [ADR 0399](0399-tokens-service-accounts-certificates.md)

## Context

The security plugin has an allowlist: when it is on, OpenSearch answers only the requests it names, whatever the roles of a user
allow. On an edge device that only takes logs this closes everything else with one file. Edgewit answered `api/allowlist` with "no
handler found". ADR 0364 left it out because OpenSearch shows it only to an administrator with a certificate, but a role with
`restapi:admin/allowlist` opens it too.

## Decision

- **`allowlist.yml` in `security.config_dir` seeds the list**, as `audit.yml` does the audit configuration. It is stored as
  `_security/allowlist.json` and is the same on every node (ADR 0099). Without a file it is the list OpenSearch ships, which is off.
- **`GET`, `PUT` and `PATCH api/allowlist`** need the permission `restapi:admin/allowlist`, which `*` does not include.
- **The list is checked after the sign-in and before the permissions.** Who does not sign in gets a 401 and learns nothing of the
  list. `health` and `whoami`, which need no sign-in, are checked too, as in OpenSearch.
- **It is about what the client asked for.** Edgewit sends itself more requests for some, such as the search of a template. The
  first one notes its method and path, and the others carry that note. A request without a note is checked by its own path, so a way
  in that forgets the note refuses too much, never too little.
- **Whoever may change the list can always reach `api/allowlist`.** In OpenSearch the certificate of an administrator goes around the
  list. Edgewit has no such certificate, so a wrong list would lock everybody out until somebody edits a file.

## Differences that stay

- A path or method that does not exist is a 403 as well; OpenSearch finds out first that nobody answers it.
- A list that names an unknown method is a 400; the plugin fails with a 500.
- `PATCH` can `replace` a field that is `false` or empty. The plugin does not find these.
- A patch cannot add a second list next to `config` or remove it. The plugin allows both, and then has a list without effect.

## Left out

- `api/migrate`, `api/validate`, and `GET`, `POST` and `PUT api/cache` are in OpenSearch's specification, but OpenSearch 3.10.1 does
  not answer them: "no handler found", and 405. Edgewit does since [ADR 0516](0516-security-requests-of-the-specification.md).
- `api/nodesdn` lists the certificates of nodes that may join. OpenSearch answers it only with
  `plugins.security.nodes_dn_dynamic_config_enabled`. The nodes of an Edgewit cluster trust each other by their authority
  (`transport.tls.ca_file`, ADR 0023), so there is no list to change.

## Consequences

- Older nodes in a cluster do not check the list until they are upgraded, and an older cluster manager does not take a change.
