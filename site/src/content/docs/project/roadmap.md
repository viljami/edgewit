---
title: Roadmap
description: What comes next for Edgewit, in order, and what waits for you to tell us you need it.
---

If something here matters to you, or something missing does, say so in
[GitHub Discussions](https://github.com/viljami/edgewit/discussions): demand decides the order. What is already done is
on the [releases page](../releases/).

## Next

1. **Every query on `nested` objects, faster.** `function_score`, and `prefix` or `match_phrase_prefix` on text, still read the
   objects from `_source`: 1 to 3 seconds for the 1,000,899 objects of 200,000 documents. OpenSearch takes up to 130 ms.

## Later, if you need it


- WebAssembly plugins. [Sidecar plugins](../../guides/plugins/) cover whole features today; WebAssembly would add
  custom code per document, such as an ingest processor.
