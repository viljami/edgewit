---
title: Roadmap
description: What comes next for Edgewit, in order, and what waits for you to tell us you need it.
---

If something here matters to you, or something missing does, say so in
[GitHub Discussions](https://github.com/viljami/edgewit/discussions): demand decides the order. What is already done is
on the [releases page](../releases/).

## Next

1. **The last index settings.** `index.routing.allocation.enable`, `index.percolator.map_unmapped_fields_as_text` and a few
   others are refused as unknown. A definition copied from OpenSearch should work as it is.
2. **`terms` in `terms` with many values.** The 1,000 values of one field in each of the 1,000 values of another take 14
   times as long as in OpenSearch, 640 ms for a million documents.

## Later, if you need it


- WebAssembly plugins. [Sidecar plugins](../../guides/plugins/) cover whole features today; WebAssembly would add
  custom code per document, such as an ingest processor.
