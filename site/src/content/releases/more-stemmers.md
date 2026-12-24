---
version: 10.0.0
---

[Every stemmer of OpenSearch](../../guides/custom-analyzers/#which-stemmer), `kstem` and 14 `light_` and `minimal_` ones among them, and
[compound words](../../guides/custom-analyzers/#compound-words) with `dictionary_decompounder`; `cjk_bigram` takes `ignored_scripts` and
`output_unigrams`. `_analyze` of a long text no longer counts from its start for each token: 4,000 words take 0.03 s in a debug build, 1.57 s before.
In a cluster, upgrade every node before you use one of these filters
