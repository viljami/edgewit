# Security policy

## Reporting a vulnerability

Please do not open a public issue. Report it privately through
[GitHub's vulnerability reporting](https://github.com/viljami/edgewit/security/advisories/new), with the version
(`GET /`), the configuration that matters, and the requests that show the problem.

You get an answer from the maintainer, a fix in a new release, and credit in the advisory unless you ask for none.
Edgewit has one maintainer, so there is no promised response time.

## Supported versions

Only the newest release gets fixes, security fixes included. Releases are frequent, and a cluster is
[upgraded node by node](https://viljami.github.io/edgewit/guides/upgrading-a-cluster/) without stopping writes or
searches. A fix is not ported to older major versions; each major version has a page that lists what it changes.

## What counts

A vulnerability is a way to do what the configuration should prevent: to read, change or delete data without the
permission, to sign in without credentials, to learn a secret from an answer, a log or a file, or to take a node down as a
user with ordinary read or write permissions.

These are documented choices, not vulnerabilities:

- a node with security turned off answers everyone who can reach it;
- nodes trust each other's transport port, which needs [mutual TLS](https://viljami.github.io/edgewit/guides/clustering/)
  on a network you do not trust;
- Edgewit is built for private networks and is not hardened to face the internet;
- a request with both `Content-Length` and `Transfer-Encoding: chunked` is read by its chunks, and not refused. Where
  untrusted clients reach a node, a reverse proxy in front of it has to refuse or normalize such requests;
- a [notification channel](https://viljami.github.io/edgewit/guides/notifications/#decide-where-messages-may-go) may name
  a host in a private network, as in OpenSearch, unless `notifications.host_deny_list` names it.

## How Edgewit is checked

Shipped code contains no `unsafe` of its own. CI fails on a known advisory in a shipped dependency, on a dependency from outside
crates.io, and on a secret in any commit.
[Support and security](https://viljami.github.io/edgewit/project/support/) says more.
