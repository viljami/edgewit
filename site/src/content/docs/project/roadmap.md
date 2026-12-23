---
title: Roadmap
description: What comes next for Edgewit, in order, and what waits for you to tell us you need it.
---

If something here matters to you, or something missing does, say so in
[GitHub Discussions](https://github.com/viljami/edgewit/discussions): demand decides the order. What is already done is
on the [releases page](../releases/).

## Next

1. **Documents that conflict with the mapping.** `ignore_malformed` skips a value that does not fit
   ([since vNEXT](../../guides/mappings/#one-bad-value)). Next: the same for a value where an object belongs, asked for in
   [OpenSearch issue 23745](https://github.com/opensearch-project/OpenSearch/issues/23745).

1. **Synonyms through an API.** Change a list of synonyms with a request, without closing the index or a file on each node.

1. **Encrypted snapshots, and a new key.** Snapshot repositories encrypted like the [data directory](../../guides/encryption/),
   and a way to change its key.

1. **Thai.** The last of OpenSearch's 35 [language analyzers](../../guides/mappings/#searching-in-your-language). It needs
   the Java runtime's dictionary.

## Clustering

These come beside the list above, one at a time:

1. **Search replicas.** Nodes that only search, so heavy searches never slow writes down.

1. **Traffic control.** Adaptive replica selection, weighted routing and zone decommission.

## Smaller steps

- **Change feed:** polls that skip unchanged documents, reads that wait for the next change, and document- and
  field-level security.

- **`nested` queries on large results:** one that matches 226,084 of a million documents takes 6 seconds today, because
  the objects are read from `_source`.

- **Audit log:** the `COMPLIANCE_EXTERNAL_CONFIG` event.

## Later, if you need it

- Single sign-on: OIDC, SAML, LDAP and JWT.

- SQL and PPL in a cluster.

- Limits on memory, image size and latency that CI enforces.

- WebAssembly plugins. [Sidecar plugins](../../guides/plugins/) cover whole features today; WebAssembly would add
  custom code per document, such as an ingest processor.
