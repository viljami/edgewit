---
title: Services that act for people
description: Give a service a ten-minute token to act as the user who asked, or an account of its own without a password that a person knows.
---

An assistant, a report job or a small web application often needs data that only its user may see. Instead of handing it a
password, give it one of these:

| | Acts as | Ends |
|---|---|---|
| [A token on behalf of a user](#tokens-on-behalf-of-a-user) (25.4.0) | the user who asked for it | after ten minutes at most |
| [A service account](#service-accounts) (25.4.0) | itself | when it gets a new token, or is deleted |
| [An API key](../users-and-roles/#api-keys) | itself, with the permissions listed in the key | when you say, or when it is revoked |

## Tokens on behalf of a user

Ann asks the report service for last month's orders. It gets a token of hers for five minutes, searches with it, and sees
the orders that Ann may see.

### Turn them on

They need two keys, which you make once and keep out of files that others read:

```sh
export OBO_SIGNING_KEY=$(openssl rand -base64 64 | tr -d '\n')
export OBO_ENCRYPTION_KEY=$(openssl rand -base64 32)
```

`config.yml` in [`security.config_dir`](../single-sign-on/#set-it-up) names them:

```yaml
_meta:
  type: config
  config_version: 2
config:
  dynamic:
    on_behalf_of:
      enabled: true
      signing_key: ${env.OBO_SIGNING_KEY}
      encryption_key: ${env.OBO_ENCRYPTION_KEY}
    authc:
      passwords:
        order: 0
        http_authenticator: {type: basic, challenge: true}
        authentication_backend: {type: internal}
```

Give every node of a cluster the same keys. Then let people ask for tokens, with a role that has this permission:

```sh
curl -u admin:$PASSWORD -X PUT localhost:9200/_plugins/_security/api/roles/token_maker \
  -H 'content-type: application/json' -d '{"cluster_permissions": ["security:obo/create"]}'
```

### Make one and use it

```sh
curl -u ann:$ANN_PASSWORD -X POST localhost:9200/_plugins/_security/api/generateonbehalfoftoken \
  -H 'content-type: application/json' \
  -d '{"description": "orders of November", "service": "reports", "durationSeconds": 120}'
```

```json
{"user": "ann", "authenticationToken": "eyJ…", "durationSeconds": 120}
```

The service sends it with each request:

```sh
curl -H "Authorization: Bearer $TOKEN" localhost:9200/orders/_search
```

| In the body | Default | |
|---|---|---|
| `description` | required | What the token is for |
| `service` | `self-issued` | Who gets it |
| `durationSeconds` | 300 | At most 600 |

- **What it may do** is what the user's roles allow. The roles are those of the moment it was made; when a role changes, so
  does what the token may do.
- **What it may not do:** make another token, an API key or a new password for the user.
- **Taking one back** is not possible. Keep the time short, or change the signing key and restart, which ends them all.
- **Reading one:** anybody who has it can read the user's name and the service in it, but not the roles, unless you left out
  `encryption_key`.

## Service accounts

A nightly job has no user behind it. Give it an internal user that is marked as a service, and roles as for anybody else:

```sh
curl -u admin:$PASSWORD -X PUT localhost:9200/_plugins/_security/api/internalusers/nightly \
  -H 'content-type: application/json' \
  -d '{"attributes": {"service": "true", "enabled": "true"}, "opendistro_security_roles": ["orders_reader"]}'

curl -u admin:$PASSWORD -X POST localhost:9200/_plugins/_security/api/internalusers/nightly/authtoken
```

```json
{"status": "OK", "message": "'nightly' authtoken generated Basic auth token with user=nightly, password=…"}
```

The job signs in with that name and password. It is shown this once. Ask again for a new one, and the old one stops working.
Nobody can choose the password of a service account, so none is easy to guess or used elsewhere.

`GET /_plugins/_security/api/internalusers?filterBy=service` lists these accounts, and `filterBy=internal` the others.
