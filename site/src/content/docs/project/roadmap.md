---
title: Roadmap
description: What comes next for Edgewit, in order, and what waits for you to tell us you need it.
---

If something here matters to you, or something missing does, say so in
[GitHub Discussions](https://github.com/viljami/edgewit/discussions): demand decides the order. What is already done is
on the [releases page](../releases/).

## Next, in this order

1. **No acknowledged write is lost.** A write that a node acknowledged survives a failover in every case we can produce.
   Replicas take the new primary's version of each document since 3.47; the remaining cases are being tested.
2. **The same limit for searches between nodes.** A search past a queue of 1000 gets a 429 today, from the node its
   client asks. The parts of a search that nodes send each other will count too, as writes do since 5.1.0.
3. **`_reindex` from a remote OpenSearch.** Copy an index into Edgewit without an export.
4. **Data streams.** Create, write, search and roll over together, as newer log shippers expect.
5. **Forward to a central OpenSearch.** An edge site keeps its own data, and its changes go on to a real OpenSearch
   through `_bulk`, built on the [change feed](../../guides/change-feed/).
6. **Custom analyzers, and the last 5 of OpenSearch's 35 language analyzers.** [30 languages](../../guides/mappings/#searching-in-your-language)
   work today.

## Clustering

These come beside the list above, one at a time:

1. **Remote-backed storage.** Segments and the write-ahead log in object storage, so a lost node's shards come back
   without a live copy.
2. **Searchable snapshots and search replicas.** Indices searched straight from a snapshot repository, and nodes that
   only search.
3. **Traffic control.** Adaptive replica selection, weighted routing and zone decommission.

Smaller gaps: balancing by shard size, `total_shards_per_node`, `_cluster/stats`, and `level=shards` in health.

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
