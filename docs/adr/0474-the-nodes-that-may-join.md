# 0474: The nodes that may join

- Date: 2026-12-29
- Changes: [ADR 0023](0023-replicas-and-cluster-operations.md), [ADR 0420](0420-only-some-requests-are-answered.md)

## Context

The transport trusts every certificate that the authorities in `transport.tls.ca_file` signed (ADR 0023). A company's authority signs
more than the nodes of one cluster. Whoever holds any of its certificates, such as a web server's, could call the transport, which
knows no users: it can read and write every index. OpenSearch answers only certificates whose names are in `plugins.security.nodes_dn`,
and with `plugins.security.nodes_dn_dynamic_config_enabled` its REST API adds names. Edgewit had neither.

## Decision

- **`security.nodes_dn` names the nodes**, by the subject of their certificates (`CN=node-1,O=Example`), with `*`, `?` and
  `/regular expressions/`, and without regard to case. A subject also matches without its spaces. These are OpenSearch's rules.
- **`security.nodes_dn_dynamic_config_enabled` opens `api/nodesdn`**: entries with a name, each a list `nodes_dn`. `nodes_dn.yml` in
  `security.config_dir` seeds them. They are stored as `_security/nodes_dn.json` and are the same on every node (ADR 0099). The API
  needs `restapi:admin/nodesdn`, which `*` does not include. Without the setting it is "no handler found", as in OpenSearch.
- **Each request on the transport is checked**, not each connection, so a name that is removed counts at once for a node that is
  connected. The certificate is read once per connection. A refused node gets a 403 that names its certificate, and the node that
  refuses logs each name once.
- **Without either setting every certificate of the authority counts**, as before. OpenSearch then answers none but those with a
  special object id. Doing the same would stop every cluster that upgrades.
- **A node that the names leave out does not start.** Its own configuration is what the other nodes have too, so they would refuse it.
  In OpenSearch such a cluster starts and does not form. The entries of the REST API do not count here: they may be older than the
  certificate.
- **In a variable, `;` separates the names**, because names have commas.
- **A `PATCH` that removes what is not there changes nothing** in every kind of the security REST API, as in OpenSearch. It was a 400.

## Left out

- `plugins.security.cert.oid`: an object id in a certificate that makes it a node's. Name the certificates instead.
- `GET`, `POST` and `PUT api/cache`, `api/migrate` and `api/validate`: OpenSearch 3.10.1 does not answer them either (ADR 0420). Edgewit does since [ADR 0516](0516-security-requests-of-the-specification.md).

## Consequences

- An authority that signs for others is safe to use once the nodes are named.
- A wrong list can cut nodes off. The names in the configuration always count, so the REST API cannot cut off those.
- Older nodes in a cluster do not check names until they are upgraded.
