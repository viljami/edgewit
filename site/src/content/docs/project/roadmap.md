---
title: Roadmap
description: What comes next for Edgewit, in order, and what waits for you to tell us you need it.
---

If something here matters to you, or something missing does, say so in
[GitHub Discussions](https://github.com/viljami/edgewit/discussions): demand decides the order. What is already done is
on the [releases page](../releases/).

## Next

[Scripts](../../guides/scripts/) change documents in updates, copies and ingest pipelines since 35.1.0, find, score and sort them in searches since 36.1.0, and compute over them in aggregations since 36.2.0. They weigh and choose the words of a text since 36.3.0. Since 37.0.0 they change searches in search pipelines, compute the documents of transforms, score features for learning to rank and decide when a monitor warns, and formulas in the language `expression` run wherever OpenSearch takes them. Since 37.2.0 they also give the values of [`derived` fields](../../guides/scripts/#fields-that-a-script-gives), the last place that was missing.

Since 37.4.0 a search also takes [a question instead of a query](../../guides/agentic-search/), which an agent turns into one. Since 37.7.0 [`semantic` fields](../../guides/semantic-search/#one-field-that-does-it-all) embed their own text. Since 38.1.0 [`sparse_vector` fields](../../guides/sparse-search/#numbers-instead-of-words) and [`text_image_embedding`](../../guides/semantic-search/#pictures) are there too, so every field and processor of neural search is. The settings of the security plugin follow: since 39.1.0 some indices [only grow or are for a few](../../guides/locked-indices/), and since 39.2.0 a role may use [only some requests of the security API](../../guides/users-and-roles/#switch-off-single-requests), and [revoked certificates](../../guides/more-ways-to-sign-in/#revoked-certificates) are turned away.

Since vNEXT Edgewit answers every request of OpenSearch's API specification. [Tiers](../../guides/clustering/#old-indices-on-cheaper-nodes), which move old indices to cheaper nodes, were the last.

The direction from here is parity in what is inside the requests: the settings, options and fields that are still missing, one after the other. Say what you miss, and it comes first.
What OpenSearch has and Edgewit lacks is on the compatibility page: [requests](../../reference/compatibility/#api-parity), and
[options, queries and fields](../../reference/compatibility/#not-supported-yet).

## Later, if you need it

- Tests with much more data: first a terabyte on one machine, then more on a cluster. Today's
  [benchmark](../../reference/benchmarks/#how-much-data) has 2.7 million log lines. This takes machines more than code, so if
  you can lend some, or run Edgewit on a lot of data yourself, please tell us.

- WebAssembly plugins. [Sidecar plugins](../../guides/plugins/) cover whole features today; WebAssembly would add
  custom code per document, such as an ingest processor.
