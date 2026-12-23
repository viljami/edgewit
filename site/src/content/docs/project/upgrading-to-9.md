---
title: Upgrading to 9.0
description: Edgewit 9.0 reads config.yml from the security directory, and what to check if you already have that file there.
---

Edgewit 9.0 reads `config.yml`, the file in which OpenSearch's security plugin says how users sign in. If you have no such
file next to `internal_users.yml`, there is nothing to do. Nothing changes on disk, and a cluster is upgraded
[node by node](../../guides/upgrading-a-cluster/) as before.

## If you have one

Look in the directory that `security.config_dir` names. Edgewit 8 ignored `config.yml` there. Edgewit 9 does what it says:

| In the file | 8.x | 9.0 |
|---|---|---|
| The file that OpenSearch ships, unchanged | ignored | users sign in with a password, as before |
| `basic` with `intern` is off or missing | passwords worked | passwords are refused |
| A `jwt` or `openid` domain is on | ignored | [tokens](../../guides/single-sign-on/) sign in |
| A `saml` domain is on | ignored | [users sign in at the provider](../../guides/single-sign-on/#saml) |
| An `ldap` domain is on, under `authc` or `authz` | ignored | [the directory](../../guides/single-sign-on/#ldap-and-active-directory) signs users in and gives them roles |
| A domain is on that Edgewit does not have, such as Kerberos | ignored | Edgewit does not start, and names it |
| `anonymous_auth_enabled`, `xff.enabled` or `disable_rest_auth` is `true` | ignored | Edgewit does not start |

To keep the behavior of Edgewit 8, move the file out of the directory.
