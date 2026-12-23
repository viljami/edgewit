---
title: Roadmap
description: What comes next for Edgewit, in order, and what waits for you to tell us you need it.
---

If something here matters to you, or something missing does, say so in
[GitHub Discussions](https://github.com/viljami/edgewit/discussions): demand decides the order. What is already done is
on the [releases page](../releases/).

## Next

1. **Prometheus remote write.** A Prometheus or an agent sends its samples straight to Edgewit, beside
   [OpenTelemetry metrics](../../guides/metrics/).

1. **The remaining field types.** `binary`, `match_only_text`, `wildcard`, `flat_object` and
   `geo_shape`, so that more templates and saved mappings work unchanged.

## Clustering

These come beside the list above, one at a time:

1. **Search replicas.** Nodes that only search, so heavy searches never slow writes down.

1. **Traffic control.** Adaptive replica selection, weighted routing and zone decommission.

## Smaller steps

- **`nested` queries on large results:** one that matches 226,084 of a million documents takes 6 seconds today, because
  the objects are read from `_source`.

- **Audit log:** the `COMPLIANCE_EXTERNAL_CONFIG` event.

## Later, if you need it

- Single sign-on with OpenID Connect, LDAP and SAML. [JSON Web Tokens](../../guides/single-sign-on/) work today.

- SQL and PPL in a cluster.

- Limits on memory, image size and latency that CI enforces.

- WebAssembly plugins. [Sidecar plugins](../../guides/plugins/) cover whole features today; WebAssembly would add
  custom code per document, such as an ingest processor.
