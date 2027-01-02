---
title: Certificates, Kerberos and proxies
description: Sign in to Edgewit with a client certificate, a Kerberos ticket or through a proxy, or let requests without credentials in, configured as in OpenSearch.
---

People and machines often have something better than a password already: a certificate, the sign-in of their computer, or a
proxy that knows them. OpenSearch's own `config.yml` sets all of these up here too.

| Way to sign in | `http_authenticator` | `authentication_backend` |
|---|---|---|
| [Client certificate](#client-certificates): services, devices, log shippers (22.4.0) | `clientcert` | `noop` |
| [Kerberos](#kerberos): Active Directory and MIT Kerberos (22.4.0) | `kerberos` | `noop` |
| [A proxy](#a-proxy) such as oauth2-proxy or an ingress controller (22.4.0) | `proxy` or `extended-proxy` | `noop` |
| [Nobody](#requests-without-credentials): requests without credentials (21.1.0) | a setting | |

[Single sign-on](../single-sign-on/) has OpenID Connect, SAML, JSON Web Tokens and LDAP, and explains
[where `config.yml` goes](../single-sign-on/#set-it-up) and how the domains in it follow each other. The examples below are
domains under `config.dynamic.authc`. Keep a domain for passwords after them, so that the admin user can always get in.

What a user may do still comes from [roles and role mappings](../users-and-roles/).

## Client certificates

Edgewit needs HTTPS, and the certificate of the authority that signs those of your clients:

```sh
EDGEWIT_TLS__CERT_FILE=/certs/edgewit.pem
EDGEWIT_TLS__KEY_FILE=/certs/edgewit-key.pem
EDGEWIT_TLS__CLIENT_CA_FILE=/certs/clients-ca.pem
```

```yaml
      machines:
        order: 0
        http_authenticator:
          type: clientcert
          challenge: false
          config:
            username_attribute: cn
            roles_attribute: ou
        authentication_backend:
          type: noop
```

```sh
curl --cert shipper.pem --key shipper-key.pem https://search.example.com:9200/logs/_search
```

| Setting | Default | What it does |
|---|---|---|
| `username_attribute` | the whole subject | What names the user: a type in the subject such as `cn`, or `san:` with a kind of subject alternative name |
| `roles_attribute` | none | What names the backend roles, in the same way. All values count |
| `skip_users` | none | Whole subjects that sign in another way, with `*`: `['CN=probe,*']` |

- **Subject alternative names:** `san:rfc822name:*@example.com` takes the first mail address that fits. The kinds are `rfc822name`,
  `dnsname`, `uniformresourceidentifier` and `ipaddress`; without a pattern, any fits.
- **The whole subject** starts with its most specific part and has no spaces after the commas: `CN=shipper,OU=logs,O=Example`. Write it
  like this in role mappings. A certificate without the attribute you chose goes by its whole subject too.
- **Clients without a certificate** can still use the other domains. `tls.client_auth: required` turns them away
  during the handshake, health checks included.
- **A certificate of another authority,** or an expired one, ends the handshake.
- **To lock a certificate out** before it expires, [revoke it](#revoked-certificates), or put its subject in `skip_users`.
- **Who am I:** `principal` in `GET /_plugins/_security/authinfo` is the subject of the certificate that the client showed.

### Revoked certificates

Give Edgewit the revocation lists of your authorities (39.2.0), PEM or DER:

```toml
[tls]
client_ca_file = "/certs/ca.pem"
client_crl_file = "/certs/revoked.pem"
```

- **A revoked certificate** ends the handshake, whatever else the client would sign in with.
- **Replace the file** whenever your authority publishes a new list. The next connection with a certificate goes by it, without
  a restart. Write the new list beside the old one and rename it, so that nobody meets half a file.
- **Keep every list fresh:** a certificate whose authority has no list in the file, or only one past its `Next Update`, is refused
  too. So is every certificate while the file is missing.
- **Connections that are open** stay open until the client closes them.
- **Authorities between** yours and the client are not looked up, unless you set `client_crl_whole_chain = true`. The file then needs
  their lists as well.

With `openssl`, an authority revokes a certificate and writes its list like this:

```sh
openssl ca -config ca.cnf -revoke shipper.pem
openssl ca -config ca.cnf -gencrl -out revoked.pem
```

## Kerberos

People who signed in on their computer are signed in here too, without typing anything. Edgewit needs a keytab: the key of its
own account at the Kerberos server.

With MIT Kerberos:

```sh
kadmin -q "addprinc -randkey HTTP/search.example.com"
kadmin -q "ktadd -k http.keytab HTTP/search.example.com"
```

With Active Directory, make a user for Edgewit, tick "This account supports Kerberos AES 256 bit encryption", and run:

```bat
ktpass /princ HTTP/search.example.com@EXAMPLE.COM /mapuser edgewit@EXAMPLE.COM /crypto AES256-SHA1 /ptype KRB5_NT_PRINCIPAL /pass * /out http.keytab
```

Then tell Edgewit its name and where the keytab is. OpenSearch's `plugins.security.kerberos.acceptor_principal` and
`plugins.security.kerberos.acceptor_keytab_filepath` work as well:

```sh
EDGEWIT_SECURITY__KERBEROS__ACCEPTOR_PRINCIPAL=HTTP/search.example.com
EDGEWIT_SECURITY__KERBEROS__ACCEPTOR_KEYTAB_FILEPATH=/run/secrets/http.keytab
```

```yaml
      company:
        order: 0
        http_authenticator:
          type: kerberos
          challenge: true
          config:
            strip_realm_from_principal: true
        authentication_backend:
          type: noop
```

```sh
kinit ann
curl --negotiate -u : https://search.example.com:9200/_plugins/_security/authinfo
```

- **Browsers** send tickets only to sites they trust: set the policy `AuthServerAllowlist` in Chrome and Edge, or
  `network.negotiate-auth.trusted-uris` in Firefox, to the address of Edgewit.
- **Passwords next to tickets:** `challenge: true` asks every client for a ticket and never gets to the next domain. With `challenge: false`,
  clients that send a ticket unasked, such as `curl --negotiate`, still sign in with it.
- **User names:** `ann`, or `ann@EXAMPLE.COM` with `strip_realm_from_principal: false`. Use the long names if your realm
  trusts others, because `ann` of another realm is otherwise the same user.
- **Groups:** a ticket brings no backend roles. Add an `authz` domain with [LDAP](../single-sign-on/#ldap-and-active-directory), or map users by name.
- **Only AES:** RC4 and DES keys are not used. Edgewit does not start if the keytab has no AES key for its name.
- **A refused ticket** gets a 401. With `EDGEWIT_LOG__LEVEL=debug` the log says why, for example `the clock of its sender differs by more
  than 5 minutes`. The keytab and the name in it must fit the address that clients use.
- **Edgewit never calls the Kerberos server,** so it needs no `krb5.conf`.

We tried it with curl and MIT Kerberos, not with Active Directory yet.

## A proxy

A proxy in front of Edgewit signs people in, and passes their names on in headers:

```yaml
config:
  dynamic:
    http:
      xff:
        enabled: true
        internalProxies: '10\.0\.0\.5'
    authc:
      proxy:
        order: 0
        http_authenticator:
          type: proxy
          challenge: false
          config:
            user_header: x-forwarded-user
            roles_header: x-forwarded-groups
        authentication_backend:
          type: noop
```

:::caution
Whoever has an address that `internalProxies` matches can sign in as anyone. Name your proxy there: the default is every private
network. Have the proxy remove these headers from what clients send.
:::

| Setting | Default | What it does |
|---|---|---|
| `http.xff.internalProxies` | the private networks | A regular expression that the whole address of a proxy matches |
| `http.xff.remoteIpHeader` | `X-Forwarded-For` | The header with the client's address. Without it, the headers below do not count |
| `user_header` | required | The header with the user name |
| `roles_header` | none | The header with the backend roles |
| `roles_separator` | `,` | A regular expression for what separates them |
| `attr_header_prefix` | none | With `extended-proxy`: headers that start like this become attributes. `x-ext-dept` with the prefix `x-ext-` is `${attr.proxy.dept}` in roles |

With `http.xff`, role mappings by host, the audit log and the lockout after wrong passwords go by the address of the
client, not that of the proxy.

## Requests without credentials

A public dashboard or a status page needs no sign-in:

```yaml
config:
  dynamic:
    http:
      anonymous_auth_enabled: true
```

A request without an `Authorization` header is then the user `opendistro_security_anonymous`, with the backend role
`opendistro_security_anonymous_backendrole`. It may do nothing until you map that role:

```sh
curl -u admin:$PASSWORD -X PUT localhost:9200/_plugins/_security/api/rolesmapping/status_reader \
  -H 'content-type: application/json' \
  -d '{"backend_roles": ["opendistro_security_anonymous_backendrole"]}'
```

A wrong password stays a 401.

## Act as another user

A service that works for many people can sign in once and name the person in each request (39.1.0). Say who may be whom, in the
environment or in the configuration file:

```yaml
environment:
  plugins.security.authcz.rest_impersonation_user.portal: "ann,bob,team-*"
```

```bash
curl -u 'portal:changeme-Correct-Horse-7' localhost:9200/orders/_search \
  -H 'opendistro_security_impersonate_as: ann'
```

The request has the roles of `ann`, with their `dls` and `fls`, and none of `portal`'s. The user must be an internal one or
one of your [LDAP directory](../single-sign-on/). Otherwise the answer is a `403`: `No such user:ann`, or
`'portal' is not allowed to impersonate as 'ann'`. The [audit log](../audit-logs/) names both.

Leave `admin` out of such a list, and out of its patterns: whoever has the password of `portal` is then `admin` too.

## Names that are refused

A user name that starts with `token:` or `plugin:` gets a 401 from all of these, because API keys and plugins have such names.
