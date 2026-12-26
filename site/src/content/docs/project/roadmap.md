---
title: Roadmap
description: What comes next for Edgewit, in order, and what waits for you to tell us you need it.
---

If something here matters to you, or something missing does, say so in
[GitHub Discussions](https://github.com/viljami/edgewit/discussions): demand decides the order. What is already done is
on the [releases page](../releases/).

## Next

1. **Alerts about single documents.** Monitors that tell about each log line that matches, and monitors that run others in order.
2. **Memories that run out.** [Containers for the memory of agents](../../guides/agent-memory/) keep everything until you remove it. In OpenSearch 3.10 they can also have a `retention_policy`.

## Later, if you need it


- WebAssembly plugins. [Sidecar plugins](../../guides/plugins/) cover whole features today; WebAssembly would add
  custom code per document, such as an ingest processor.
