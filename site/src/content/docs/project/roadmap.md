---
title: Roadmap
description: What comes next for Edgewit, in order, and what waits for you to tell us you need it.
---

If something here matters to you, or something missing does, say so in
[GitHub Discussions](https://github.com/viljami/edgewit/discussions): demand decides the order. What is already done is
on the [releases page](../releases/).

## Next

1. **The last index settings.** `index.routing.allocation.enable` and a few others are refused as unknown. A definition copied from OpenSearch should work as it is.

2. **Search by meaning, without a program of your own.** [Models over the network](../../guides/models/) are there (22.0.0). Next, Edgewit makes the vectors itself while documents come in, and turns the question into one with the `neural` query.
3. **Models inside Edgewit.** Small models that run on the machine itself, off unless you turn them on.
4. **Better rankings.** [Words with weights](../../guides/vector-search/#words-with-weights) are there (vNEXT). Next, reranking the first hits with a model, and rankings learned from what people click.
5. **Something is odd.** Anomaly detection on a stream of measurements.
6. **Answers from your documents,** with the sources they come from, and agents that use searches as tools.

## Later, if you need it


- WebAssembly plugins. [Sidecar plugins](../../guides/plugins/) cover whole features today; WebAssembly would add
  custom code per document, such as an ingest processor.
