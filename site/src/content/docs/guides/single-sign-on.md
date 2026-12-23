---
title: Single sign-on
description: Let users of your identity provider sign in to Edgewit with OpenID Connect or JSON Web Tokens, configured as in OpenSearch.
---

Users can sign in with an identity you already manage, instead of a password kept in Edgewit. The configuration is
OpenSearch's own `config.yml`, so a file you have works here too (vNEXT).

| Way to sign in | `http_authenticator` | `authentication_backend` |
|---|---|---|
| User name and password in Edgewit | `basic` | `intern` |
| [OpenID Connect](#openid-connect): Keycloak, Entra ID, Okta | `openid` | `noop` |
| [JSON Web Token](#json-web-tokens) with a key you copy | `jwt` | `noop` |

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

If the file asks for something Edgewit does not have, such as Kerberos, client certificates or anonymous access, Edgewit
does not start and says which domain it is. Set `http_enabled: false` on it.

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
- **Claims in roles:** each claim is an attribute. `${attr.jwt.department}` works in index patterns and in
  document-level security.
- **Expired tokens** are refused at once, and they do not count as failed logins.
- **Always set `required_audience`** if your provider signs tokens for other services with the same key. Without it, their
  tokens work here too.

## Check who you are

```sh
curl -H "Authorization: Bearer $TOKEN" localhost:9200/_plugins/_security/authinfo
```

The answer shows the user name, the backend roles, the attributes and the roles they map to.
