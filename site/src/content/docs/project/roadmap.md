---
title: Roadmap
description: What comes next for Edgewit, in order, and what waits for you to tell us you need it.
---

If something here matters to you, or something missing does, say so in
[GitHub Discussions](https://github.com/viljami/edgewit/discussions): demand decides the order. What is already done is
on the [releases page](../releases/).

## Next

[Scripts](../../guides/scripts/) change documents in updates and copies since vNEXT. In this order they come to:

1. Ingest pipelines: the `script` processor, and `if` on every processor.
2. Searches: `script` queries and fields, `script_score` in Painless, and sorting by a script.
3. Aggregations: `scripted_metric`, and scripts in the others.

What comes after that depends on what people need, so this is a good time to say what you miss.
What OpenSearch has and Edgewit lacks is on the compatibility page: [requests](../../reference/compatibility/#api-parity), and
[options, queries and fields](../../reference/compatibility/#not-supported-yet).

## Later, if you need it

- Tests with much more data: first a terabyte on one machine, then more on a cluster. Today's
  [benchmark](../../reference/benchmarks/#how-much-data) has 2.7 million log lines. This takes machines more than code, so if
  you can lend some, or run Edgewit on a lot of data yourself, please tell us.

- WebAssembly plugins. [Sidecar plugins](../../guides/plugins/) cover whole features today; WebAssembly would add
  custom code per document, such as an ingest processor.
