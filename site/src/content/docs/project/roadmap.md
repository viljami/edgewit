---
title: Roadmap
description: What comes next for Edgewit, in order, and what waits for you to tell us you need it.
---

If something here matters to you, or something missing does, say so in
[GitHub Discussions](https://github.com/viljami/edgewit/discussions): demand decides the order. What is already done is
on the [releases page](../releases/).

## Next

1. **The last analysis parts.** `hunspell`, the tokenizers `classic` and `uax_url_email`, `min_hash`, and filters with a
   condition.

## Smaller steps

- **`nested` queries for text on large results:** one that may match 42,526 of 200,000 documents takes 3.2 seconds, because
  the objects are read from `_source`. The same query without text takes 44 ms (vNEXT).

## Later, if you need it


- SQL and PPL in a cluster.

- WebAssembly plugins. [Sidecar plugins](../../guides/plugins/) cover whole features today; WebAssembly would add
  custom code per document, such as an ingest processor.
