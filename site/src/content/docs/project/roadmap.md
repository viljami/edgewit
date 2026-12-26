---
title: Roadmap
description: What comes next for Edgewit, in order, and what waits for you to tell us you need it.
---

If something here matters to you, or something missing does, say so in
[GitHub Discussions](https://github.com/viljami/edgewit/discussions): demand decides the order. What is already done is
on the [releases page](../releases/).

## Next

1. **The index settings that are still missing.** Those that change answers are refused as
   unknown: `index.query_string.lenient`, `index.analyze.max_token_count`, `index.write.wait_for_active_shards` and a few
   more. A definition copied from OpenSearch should work as it is.
2. **Large joins and `parent` aggregations.** A `has_child` that matches most of a million documents takes three times as
   long as in OpenSearch, and so does a `parent` aggregation in 1,000 buckets.

## Later, if you need it


- WebAssembly plugins. [Sidecar plugins](../../guides/plugins/) cover whole features today; WebAssembly would add
  custom code per document, such as an ingest processor.
