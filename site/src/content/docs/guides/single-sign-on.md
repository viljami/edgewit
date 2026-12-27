---
title: Single sign-on
description: Let users of your identity provider sign in to Edgewit with OpenID Connect, SAML, JSON Web Tokens, LDAP or Active Directory, configured as in OpenSearch.
---

Users can sign in with an identity you already manage, instead of a password kept in Edgewit. The configuration is
OpenSearch's own `config.yml`, so a file you have works here too (9.0.0).

| Way to sign in | `http_authenticator` | `authentication_backend` |
|---|---|---|
| User name and password in Edgewit | `basic` | `intern` |
| [OpenID Connect](#openid-connect): Keycloak, Entra ID, Okta, also with [OpenSearch Dashboards](#sign-in-to-opensearch-dashboards) (10.0.0) | `openid` | `noop` |
| [SAML](#saml): ADFS, Okta, Entra ID, Keycloak, with OpenSearch Dashboards (10.0.0) | `saml` | `noop` |
| [JSON Web Token](#json-web-tokens) with a key you copy | `jwt` | `noop` |
| [LDAP or Active Directory](#ldap-and-active-directory): the password they have there (10.0.0) | `basic` | `ldap` |

[Client certificates, Kerberos, proxies and requests without credentials](../more-ways-to-sign-in/) have a guide of their own.

What an identity may do still comes from [roles and role mappings](../users-and-roles/).

## Set it up

Put `config.yml` next to the other security files, in the directory that `security.config_dir`
(`EDGEWIT_SECURITY__CONFIG_DIR`) names:

```yaml
_meta:
  type: config
  config_version: 2
config:
  dynamic:
    authc:
      tokens:
        order: 0
        http_authenticator:
          type: jwt
          challenge: false
          config:
            signing_key: ${env.JWT_KEY}
            roles_key: roles
        authentication_backend:
          type: noop
      passwords:
        order: 1
        http_authenticator:
          type: basic
          challenge: true
        authentication_backend:
          type: intern
```

- **Order:** Edgewit tries the domains from the lowest `order` up. The first one that accepts the request wins.
- **Challenge:** a domain with `challenge: true` asks for its credentials when they are missing, and later domains are not
  tried. Set it to `true` on the last domain only.
- **Secrets:** write `${env.NAME}` and set the environment variable. `${env.NAME:-default}` and `${envbase64.NAME}` work too.
- **Changes:** Edgewit reads the file when it starts. In a cluster, give every node the same file.
- **Without the file,** users sign in with a password, as before.

Keep the `passwords` domain. The admin user is your way in when the identity provider is down.

If the file asks for something Edgewit does not have, Edgewit does not start and says which domain it is. Set `http_enabled: false` on it.

## OpenID Connect

Edgewit asks your provider for the keys that check its tokens, and follows when the provider changes them:

```yaml
      company:
        order: 0
        http_authenticator:
          type: openid
          challenge: false
          config:
            openid_connect_url: https://id.example.com/realms/shop/.well-known/openid-configuration
            subject_key: preferred_username
            roles_key: [realm_access, roles]
            required_audience: edgewit
        authentication_backend:
          type: noop
```

A client gets a token from the provider and sends it as `Authorization: Bearer`. The settings of
[JSON Web Tokens](#json-web-tokens) apply, except `signing_key`. These come on top:

| Setting | Default | What it does |
|---|---|---|
| `openid_connect_url` | required | The provider's discovery document |
| `jwks_uri` | from the document | The address of the keys. Works with `type: jwt` too, for a provider without a discovery document |
| `idp_request_timeout_ms` | `5000` | How long to wait for the provider |
| `openid_connect_idp.pemtrustedcas_filepath` | the system's | The authority that signed the provider's certificate. A relative path starts in `security.config_dir` |
| `openid_connect_idp.verify_hostnames` | `true` | Whether the certificate must name the provider's host |
| `openid_connect_idp.enable_ssl_client_auth`, `pemcert_filepath`, `pemkey_filepath` | off | A certificate that Edgewit shows to the provider |

- **When the provider is down,** tokens it signed before still work, with the keys Edgewit has. It fetches them when the
  first token comes, and has none after a restart until the provider answers.
- **A key that the provider takes back** stops working within an hour. A new key works at once.
- **`http://` works, but don't use it.** Whoever can change the answer on the way decides who signs in.

### Sign in to OpenSearch Dashboards

Dashboards sends the browser to your provider, and passes the user's token on to Edgewit with every request. This setup was
tried with OpenSearch Dashboards 3.10 and Keycloak 26.8.

**At the provider,** register a confidential client `opensearch-dashboards`:

- **Address after signing in:** `https://dashboards.example.com/auth/openid/login`, and `https://dashboards.example.com` after signing out. In
  Keycloak, put `https://dashboards.example.com/*` in both fields.
- **Roles in the ID token:** that is the token Dashboards sends. Keycloak puts roles only in the access token: add a mapper
  of the type *User Realm Role* to the client, with the claim name `roles`, *Multivalued* and *Add to ID token* on.

**In `config.yml`** of Edgewit, the audience is the client. The server of Dashboards signs in with a password, so keep that domain
too:

```yaml
    authc:
      company:
        order: 0
        http_authenticator:
          type: openid
          challenge: false
          config:
            openid_connect_url: https://id.example.com/realms/shop/.well-known/openid-configuration
            subject_key: preferred_username
            roles_key: roles
            required_audience: opensearch-dashboards
        authentication_backend:
          type: noop
      passwords:
        order: 1
        http_authenticator:
          type: basic
          challenge: true
        authentication_backend:
          type: intern
```

**The user of the Dashboards server** and the roles of your users, here everyone with the role `logs-team` at the provider. Users
need `kibana_user` to open Dashboards, and a role of their own for the data ([`logs_reader`](../users-and-roles/#set-it-up)):

```sh
api=https://edgewit.example.com:9200/_plugins/_security/api
curl -u "admin:$EDGEWIT_PASSWORD" -H 'Content-Type: application/json' -X PUT $api/internalusers/kibanaserver \
  -d "{\"password\": \"$DASHBOARDS_PASSWORD\"}"
curl -u "admin:$EDGEWIT_PASSWORD" -H 'Content-Type: application/json' -X PUT $api/rolesmapping/kibana_server \
  -d '{"users": ["kibanaserver"]}'
curl -u "admin:$EDGEWIT_PASSWORD" -H 'Content-Type: application/json' -X PUT $api/rolesmapping/kibana_user \
  -d '{"backend_roles": ["logs-team"]}'
curl -u "admin:$EDGEWIT_PASSWORD" -H 'Content-Type: application/json' -X PUT $api/rolesmapping/logs_reader \
  -d '{"backend_roles": ["logs-team"]}'
```

A `PUT` replaces a mapping: name everyone who already has the role too.

**In `opensearch_dashboards.yml`,** with the secrets in the environment of Dashboards:

```yaml
opensearch.hosts: [https://edgewit.example.com:9200]
opensearch.username: kibanaserver
opensearch.password: ${DASHBOARDS_PASSWORD}
opensearch.requestHeadersAllowlist: [authorization, securitytenant]
opensearch_security.auth.type: openid
opensearch_security.openid.connect_url: https://id.example.com/realms/shop/.well-known/openid-configuration
opensearch_security.openid.client_id: opensearch-dashboards
opensearch_security.openid.client_secret: ${OPENID_CLIENT_SECRET}
opensearch_security.openid.base_redirect_url: https://dashboards.example.com
opensearch_security.openid.scope: openid profile email
opensearch_security.cookie.secure: true
```

- **Users stay signed in** when a token expires: Dashboards gets a new one from the provider. Signing out ends the session at the
  provider too.
- **"Missing role" after signing in** means that no role is mapped to the user. The provider's roles are not in the ID token, or
  `kibana_user` is not mapped to them.
- **A page with only `"statusCode":401`** after signing in means that Edgewit refuses the token. With `EDGEWIT_LOG__LEVEL=debug`, its log says
  why, such as `the token is refused: its audience (aud) is not required_audience`.

## SAML

Users of OpenSearch Dashboards sign in at your provider and come back signed in:

```yaml
      passwords:
        order: 0
        http_authenticator:
          type: basic
          challenge: false
        authentication_backend:
          type: intern
      company:
        order: 1
        http_authenticator:
          type: saml
          challenge: true
          config:
            idp:
              metadata_url: https://id.example.com/saml/metadata
              entity_id: https://id.example.com/saml
            sp:
              entity_id: opensearch-dashboards
            kibana_url: https://dashboards.example.com
            roles_key: groups
            exchange_key: ${env.SAML_EXCHANGE_KEY}
        authentication_backend:
          type: noop
```

`passwords` comes first here, with `challenge: false`: Dashboards itself signs in with a password, and everyone else is sent
to the provider.

At the provider, register `sp.entity_id`, with `https://dashboards.example.com/_opendistro/_security/saml/acs` as the address that takes the
answers. In `opensearch_dashboards.yml`:

```yaml
opensearch_security.auth.type: saml
server.xsrf.allowlist: [/_opendistro/_security/saml/acs, /_opendistro/_security/saml/acs/idpinitiated, /_opendistro/_security/saml/logout]
```

| Setting | Default | What it does |
|---|---|---|
| `idp.metadata_url`, `idp.metadata_file` or `idp.metadata_content` | one is required | What the provider publishes about itself, with the keys that sign its answers. Edgewit asks the address again each hour, and when a new key signs |
| `idp.entity_id` | required | The provider's name in its metadata |
| `idp.pemtrustedcas_filepath`, `idp.verify_hostnames` | as for [OpenID Connect](#openid-connect) | The connection to `idp.metadata_url` |
| `sp.entity_id` | required | The name of Dashboards at the provider |
| `kibana_url` | required | The address of Dashboards, as browsers see it |
| `exchange_key` | required | At least 32 characters. Signs the tokens that users get after signing in, so whoever has it can sign in as anyone. The same on every node |
| `subject_key` | the `NameID` | The attribute that is the user name |
| `roles_key` | none | The attribute with the backend roles |
| `roles_separator` | none | What separates the roles, if they are in one text |
| `jwt.expiry` | `AUTO` | When users sign in again: with their session at the provider, or after an hour if it names no end. `NOW+30` is 30 minutes after signing in, `SESSION+5` 5 minutes after the session ends |
| `sp.forceAuthn` | `false` | Whether the provider asks for the password each time |
| `sp.signature_private_key` or `sp.signature_private_key_filepath`, `sp.signature_algorithm` | none, `RSA_SHA256` | An RSA key (`BEGIN PRIVATE KEY`) that signs what Edgewit sends to the provider |

- **The provider must sign** the answer or its assertion, with SHA-256 or longer. SHA-1 is refused.
- **Turn off encryption** of assertions at the provider. TLS protects the answer on its way.
- **When signing in fails,** Edgewit's log says why: `the answer of the identity provider does not count: its Audience is not sp.entity_id`.
- **Clocks** may be 3 minutes apart.

## JSON Web Tokens

A client sends a token that your identity provider signed:

```sh
curl -H "Authorization: Bearer $TOKEN" localhost:9200/logs/_search
```

| Setting | Default | What it does |
|---|---|---|
| `signing_key` | required, or `jwks_uri` | The key that checks the signature: a public key (`BEGIN PUBLIC KEY`), or a shared secret of at least 32 bytes in base64. A list allows several, to change keys without a gap |
| `subject_key` | `sub` | The claim with the user name. A list is a path into nested claims |
| `roles_key` | none | The claim with the backend roles: a list, or text with commas. A list here is a path, such as `[realm_access, roles]` |
| `required_audience` | none | Only tokens for this audience (`aud`). Several with commas |
| `required_issuer` | none | Only tokens of this issuer (`iss`) |
| `jwt_header` | `Authorization` | The header that carries the token |
| `jwt_url_parameter` | none | A URL parameter that may carry it instead |
| `jwt_clock_skew_tolerance_seconds` | `30` | How far the clocks may differ when `exp` and `nbf` are checked |

- **Signatures:** HS256, HS384, HS512, RS256, RS384, RS512, PS256, PS384, PS512, ES256 and ES384.
- **Roles:** map the backend roles of the token in [role mappings](../users-and-roles/), as you do for internal users.
- **Unusable public keys:** Edgewit does not start with a `signing_key` of another kind, such as Ed25519, P-521 or a
  certificate. Before 10.0.0, such a key without its `BEGIN PUBLIC KEY` line was taken for a shared secret, so anyone with the public
  key could sign tokens: update, and use a key of a kind above.
- **Claims in roles:** each claim is an attribute. `${attr.jwt.department}` works in index patterns and in
  document-level security.
- **Expired tokens** are refused at once, and they do not count as failed logins.
- **Always set `required_audience`** if your provider signs tokens for other services with the same key. Without it, their
  tokens work here too.

## LDAP and Active Directory

Users sign in with the name and password they have in your directory, and get their groups there as backend roles. For
Active Directory:

```yaml
    authc:
      directory:
        order: 0
        http_authenticator:
          type: basic
          challenge: false
        authentication_backend:
          type: ldap
          config: &directory
            enable_ssl: true
            hosts: [dc1.example.com:636, dc2.example.com:636]
            pemtrustedcas_filepath: directory-ca.pem
            bind_dn: cn=edgewit,ou=services,dc=example,dc=com
            password: ${env.DIRECTORY_PASSWORD}
            userbase: ou=people,dc=example,dc=com
            usersearch: (sAMAccountName={0})
            username_attribute: sAMAccountName
            rolebase: ou=groups,dc=example,dc=com
            rolesearch: (member={0})
            rolename: cn
            resolve_nested_roles: true
      passwords:
        order: 1
        http_authenticator:
          type: basic
          challenge: true
        authentication_backend:
          type: intern
    authz:
      groups:
        authorization_backend:
          type: ldap
          config: *directory
```

For OpenLDAP, use `uid` instead of `sAMAccountName`. Then map the groups in [role mappings](../users-and-roles/). `authc` and
`authz` work alone too: a user who came with a token gets the groups of the directory as well.

**The connection,** for both:

| Setting | Default | What it does |
|---|---|---|
| `hosts` | `localhost` | The servers, tried in order. Without a port, 389, or 636 with `enable_ssl` |
| `bind_dn`, `password` | nobody | Who searches the directory. It needs no rights but reading |
| `enable_ssl`, `enable_start_tls` | `false` | TLS from the start, or on the plain port. Use one of them: without, passwords cross the network readable |
| `pemtrustedcas_filepath`, `verify_hostnames`, `enable_ssl_client_auth`, `pemcert_filepath`, `pemkey_filepath` | the system's authorities | As for [OpenID Connect](#openid-connect) |
| `connect_timeout`, `response_timeout` | `5000`, 30 seconds | How long to wait, in milliseconds |

**Finding the user,** for both:

| Setting | Default | What it does |
|---|---|---|
| `userbase` | the whole directory | Where users are |
| `usersearch` | `(sAMAccountName={0})` | Finds the user. `{0}` is the name they typed |
| `users` | none | Several places instead, each with `base`, `search` and `order`. The first with the user counts, or all with `search_all_bases: true` |
| `username_attribute` | the whole DN | The attribute that is the user name in Edgewit (`authc` only) |
| `custom_attr_allowlist`, `custom_attr_maxval_len` | all, `36` | Which attributes roles can use, and how long they may be (`authc` only) |

**Finding the roles,** for `authz`:

| Setting | Default | What it does |
|---|---|---|
| `rolebase`, `rolesearch` | the whole directory, `(member={0})` | Where groups are and which count. `{0}` is the user's DN, `{1}` the user name, `{2}` the attribute that `userroleattribute` names |
| `roles` | none | Several places instead, each with `base` and `search` |
| `rolename` | `name` | The attribute that is the role's name, or `dn` for all of its DN |
| `userrolename` | none | Attributes of the user that name roles, such as `memberOf`. With commas |
| `rolesearch_enabled` | `true` | `false` takes only the roles of `userrolename` |
| `resolve_nested_roles`, `max_nested_depth` | `false`, `30` | Whether the groups that hold a group count too, and how many levels up |
| `nested_role_filter` | none | Groups, by DN, whose own groups don't count |
| `skip_users` | none | Users, by name or DN, who get no roles here. Name your internal users to save a question to the directory |
| `exclude_roles` | none | Roles that nobody gets |

- **An answer counts for an hour.** A new group or a disabled account takes up to an hour to reach a node where the user
  signed in before. `DELETE /_plugins/_security/api/cache` (23.9.0), the "Purge cache" button in Dashboards, makes it count
  at once on every node.
- **When the directory is down,** new sign-ins fail, but do not count as wrong passwords, so nobody is locked out by it. When
  only the directory of `authz` is down, users sign in without its roles.
- **Attributes in roles:** `${attr.ldap.department}` works in index patterns and in document-level security. Passwords are never
  among them.
- **Two users with one name** in the same place cannot sign in. The log says so.
- **Not followed:** referrals to another directory. In a forest with several domains, use the global catalog, port 3269.

## Check who you are

```sh
curl -H "Authorization: Bearer $TOKEN" localhost:9200/_plugins/_security/authinfo
```

The answer shows the user name, the backend roles, the attributes and the roles they map to.

An admin sees the domains in force, with their secrets hidden, on the "Authentication" page of Dashboards or with
`GET /_plugins/_security/api/securityconfig` (23.9.0).

## Change it over the REST API

By default only `config.yml` says how users sign in. From 25.10.0 on, a user with the permission `restapi:admin/config/update` can
change it while Edgewit runs, on every node of a cluster at once: to add a provider, or to replace a client secret. `all_access` does
not include the permission, and a role with it can only come from `roles.yml`, as in OpenSearch.

```yaml title="roles.yml"
sign_in_admin:
  cluster_permissions: ["restapi:admin/config/update"]
```

:::caution
Give this permission only to people who may run the server. They decide who anyone is, so they can become administrators, and they
can have Edgewit send its environment variables and stored secrets to any address.
:::

Change one setting with JSON Patch. The paths are those of the answer of `GET`:

```sh
curl -u "keeper:$PASSWORD" -X PATCH "$EDGEWIT/_plugins/_security/api/securityconfig" -H 'Content-Type: application/json' \
  -d '[{"op": "replace", "path": "/config/dynamic/http/anonymous_auth_enabled", "value": true}]'
```

Or replace all of it with `PUT /_plugins/_security/api/securityconfig/config` and the body `{"dynamic": {…}}`.

- **Secrets stay hidden.** Leave `**********` where `GET` shows it, and the secret in that place is kept. `${env.NAME}` works as in
  the file.
- **A change that cannot work is refused** with a `400` that says why, such as a missing certificate or no domain that is on. Nothing
  changes then.
- **Everybody signs in again** with their next request.
- **`config.yml` is not read any more** after the first change. The changes are in `sign_in.json` in the `_security` directory of the
  data directory. If you lock yourself out, stop Edgewit, delete that file on every node, and start again: `config.yml` counts again.
- With `security.source = "files"` a change is a `403`: edit `config.yml` and restart.
