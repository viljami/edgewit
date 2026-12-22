# 0099. Security changes in a cluster

Status: accepted. Spec §6 (security). Milestone C15 of the clustering plan ("admin without refusals"), part 3. Lifts
the refusal of `security.source = "api"` in a cluster (ADR 0032) and of creating and revoking API keys there
(ADR 0089).

## Context

OpenSearch keeps its security configuration (users, roles, role mappings, action groups, tenants, the audit
configuration and API keys) in a system index that every node reads, so a change through the security REST API on any
node is in force on all of them. Edgewit keeps it in `<data_dir>/_security`, one copy per node. A change on one node
would have reached only that node, so a cluster had to use `security.source = "files"` with the same files on every
node, and creating or revoking an API key answered 400.

## Decision

- **The stored security files are cluster metadata.** `_security/config.json`, `_security/audit.json` and
  `_security/api_tokens.json` are published with the other metadata files (catalog, templates, cluster settings …):
  the cluster manager writes them under its metadata lock and publishes them through Raft, and every node writes the
  ones that changed, readable by its own user only, and puts them in force at once.
- **A change on any node.** The node that takes a change through the security, audit or API key REST API computes the
  new file as before and sends it to the cluster manager over the transport; the answer comes once every live node
  applied it, so the client's next request to any node sees the change.
- **One configuration.** The manager's files are the cluster's: a node that joins takes them, whatever it seeded on
  its own first start. `security.source = "api"` (the default) works in a cluster; `"files"` still reads the files of
  each node and refuses changes.

## Consequences

- Users, role mappings, roles, the audit configuration and API keys can be changed through the REST API on any node of
  a cluster, as in OpenSearch; an API key signs in on every node, and a revoked one on none.
- **Documented divergences.** Changes made at the same time on two nodes do not merge: the later one wins. The files are
  in the Raft log of every node, as OpenSearch's security index is on every node; they hold hashes, never passwords or
  tokens, and the transport is mutual TLS.
