# 0272. How an index weighs words

Status: accepted. Spec §4.

## Context

`index.similarity` gives a name to a formula and its numbers; the `similarity` of a field takes that name, and `default` is for the fields that name none. Edgewit had `BM25` with `k1` 1.2 and `b` 0.75, and `boolean`. Shops lower `k1` and `b` so that a title that repeats a word does not win; that was a 400 for an unknown setting.

## Decision

- **Every type but `scripted`:** `BM25`, `LegacyBM25`, `boolean`, `DFR` (4 models, 2 effects), `IB` (2 distributions, 2 lambdas), both with 5 normalizations, `DFI` (3 measures), `LMDirichlet` and `LMJelinekMercer`. `scripted` needs Painless and is refused by name.
- **The formula belongs to the search.** The index keeps how often a word is in a text and how long the text is, as before. So nothing changes on disk, and a formula that is changed while the index is closed holds for the documents that are there.
- **Each formula is written as Lucene's**, with its order of `float` and `double` operations, as the last digits decide which of two documents comes first. `_explain` shows its parts under the names that Lucene gives them.
- **BM25 with any `k1` and `b` keeps its shortcuts:** the best score of a block of documents is known before they are read. The other formulas score every document that matches. Lucene does so too for most of them, but not for all.
- **The occurrences of a word in all documents**, which `DFR`, `IB`, `DFI` and the language models ask for, are counted from the word's list when a search needs them. Tantivy does not keep the sum. `dfs_query_then_fetch` adds them up over the shards.
- **`combined_fields` and `boolean` fields go by `default`**, as in OpenSearch.

## How it was compared

- 67 definitions, updates and templates, sent to OpenSearch 3.10.1 and Edgewit.
- Indices with four random similarities, random documents, and 16 kinds of queries: the scores of 12 × 60 requests in each of the last runs are equal, to the last digit of a `float`.
- 112 queries on 43 similarities and 28 explanations are kept as tests in `crates/edgewit-core/src/similarity/tests/`.

## Where Edgewit differs

- `type: scripted` is a 400.
- `discount_overlaps` holds for all documents at once. In OpenSearch the lengths are written with the documents, so documents from before a change keep the old ones.
- With `dfs_query_then_fetch`, `cross_fields`, `combined_fields` and queries that become several words count the whole index; OpenSearch 3.10.1 counts some of them on each shard.
- The error for a built-in name leaves out the `suppressed` list, and a list given as `type` is shown as `[["BM25"]]`, not `[[BM25]]`.
- `_explain` does not show the boost of a `bool` around a query apart, as before (ADR 0261).

## Consequences

A search with another formula than BM25 reads every document that matches, and the list of each of its words once more. On frequent words in large indices, BM25 is faster.
