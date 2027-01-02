# 0514: Settings that reach past the roles

- Date: 2027-01-02
- Changes: [ADR 0040](0040-document-and-field-level-security.md), which had OpenSearch's defaults of the two `dls` settings only

## Context

Six settings of OpenSearch's security plugin had no effect in Edgewit or stopped its start: two that say how far `dls`, `fls` and `masked_fields` reach, two that close indices to users whose roles open them, one that lets a user act as another, and one
that gives new passwords a shape. Each was compared with OpenSearch 3.10.1.

## Decision

- **`plugins.security.dfm_empty_overrides_all`** and **`plugins.security.dls.write_blocked`** are cluster settings, `false` by default. The first lifts each kind of restriction by itself: a role without `dls` on an index lifts the `dls` of the others, and
  leaves their `fls`. The second refuses every write of a user who does not see all of an index.
- **Only those who may use the security REST API change these two**, as in OpenSearch: a role with `cluster:admin/settings/update` would otherwise lift its own limits. That is checked where the request arrives, before it goes to the manager of a
  cluster, and it covers a `*` with `null`. The first must be persistent, as in OpenSearch. A node
  with security off knows both, as OpenSearch with its plugin disabled does; they then change nothing.
- **`security.compliance.immutable_indices`** is kept by the core, not by the security layer. So it holds for index policies, `data.retention`, jobs and the nodes of a cluster too, and not only for requests. An index request becomes a `create`.
- **`security.protected_indices.*`** is a rule of the security layer: it adds to what the roles of a user forbid. The documents disappear as if the user had a `dls` that matches nothing, so every request that honors `dls` honors it, and the others refuse
  the index.
- **`security.authcz.rest_impersonation_user`** replaces the user after the sign-in and before any check, so nothing later can tell the two apart, except the audit log, which names both. The other must be an internal user or one of the LDAP directory.
- **`security.password_validation_regex`** is a Java expression for the whole password. One that cannot be read stops the start.

## Differences that stay

- A write that `write_blocked` refuses is a 403. OpenSearch says 500 with the same text, and a `_bulk` item that is refused takes the others of its shard with it, under the text of the first.
- `_delete_by_query` and `_update_by_query` are refused at once then. OpenSearch searches first, and refuses only when something matched.
- An update or a deletion in a `_bulk` that reaches an immutable index fails alone. In OpenSearch it takes the items of its shard with it.
- The 403 of a protected index names the action. OpenSearch's has empty brackets there.
- `data.retention`, which OpenSearch does not have, leaves an immutable index alone.
- `plugins.security.allow_now_in_dls` is not offered: `now` in a `dls` works always. OpenSearch refuses such a search unless this is on.

## Consequences

- `SecurityConfig` stays what the files and the REST API hold; what the settings add is in `privileges::Rules`.
- Without a role in `security.protected_indices.roles` nobody, the administrator included, changes a protected index.
- An immutable index can only be removed by a start without the setting.
