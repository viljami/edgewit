---
title: Roadmap
description: What comes next for Edgewit, in order, and what waits for you to tell us you need it.
---

If something here matters to you, or something missing does, say so in
[GitHub Discussions](https://github.com/viljami/edgewit/discussions): demand decides the order. What is already done is
on the [releases page](../releases/).

## Next

1. **Errors of invalid index templates, word for word.** A template with a wrong setting is refused with OpenSearch's status,
   but not yet with its type and whole text. Queries have both since 19.19.0.
2. **Queries that OpenSearch refuses, refused.** Edgewit still answers some, such as a `term` with a list or a
   `geo_distance` of 0 metres. This is a major version, because a search that works today will fail.

## Later, if you need it


- WebAssembly plugins. [Sidecar plugins](../../guides/plugins/) cover whole features today; WebAssembly would add
  custom code per document, such as an ingest processor.
