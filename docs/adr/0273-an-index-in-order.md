# 0273. An index that keeps its documents in order

Status: accepted. Spec §4.

## Context

`index.sort.*` keeps the documents of each segment in the order of up to several fields. A search that asks for the same order can stop after its first hits. Edgewit refused the settings as unknown. Its sorts by one number were fast already, as they skip blocks of documents by the lowest and highest value; sorts by a `keyword`, or by several fields, read every document that matches.

## Decision

- **One hidden column.** Each document of an index with `index.sort` gets a key in the column `_order`, and tantivy, which can sort by one column, writes and merges segments in the order of the keys. An index that sorts by one number has a `u64` as the key. Any other has bytes: the values one after another, written so that the bytes compare as the values do, inverted for `desc`.
- **Only new indices with the setting have the column.** Nothing changes for others, on disk or in what they find. The order is chosen once, as in OpenSearch.
- **A search follows the order** when its `sort` is the index's, or the first entries of it, with `_doc` after them or not: the same fields, directions, `mode` and `missing`. It then stops in each segment as a search without a sort does: once it has its hits, and has counted up to `track_total_hits`.
- **The segment decides, not only the settings.** A search takes the shortcut only in a shard whose schema has the column.
- **Ties between segments** go by the lowest sequence number in a segment, read from its column; the first document of a sorted segment is no longer the first that was written.

## How it was compared

- 41 definitions, 16 orders with 9 searches each, updates, templates and resizes, sent to OpenSearch 3.10.1 and Edgewit.
- 15 compat tests with 24 documents each, in `crates/edgewit-e2e/tests/compat/index_sort.rs`.
- Searches of an index with an order and of the same documents without one find the same, before a merge, after it and after a restart (`crates/edgewit-core/src/search/tests/kept_order.rs`).

## Where Edgewit differs

- `flat_object` is refused; OpenSearch accepts it.
- Which of several equal documents comes first can differ after a merge.

## Consequences

200,000 orders of 4,000 customers in one shard, the first 10 of a sort, the median of 25 searches, OpenSearch and Edgewit on the same machine:

| Sort | OpenSearch | OpenSearch, in order | Edgewit | Edgewit, in order |
|---|---|---|---|---|
| customer, newest first | 6.4 ms | 2.2 ms | 5.4 ms | 1.3 ms |
| the same, one level of three | 3.4 ms | 1.4 ms | 4.2 ms | 1.4 ms |
| customer | 2.1 ms | 1.3 ms | 6.9 ms | 1.3 ms |
| newest first | 2.3 ms | 1.3 ms | 1.1 ms | 1.0 ms |

- The order costs 16% more disk (12.8 instead of 11.0 MB) and 15% more time to index (6.2 instead of 5.4 seconds). A sort by one date gains nothing in Edgewit.
- Measuring it showed that the first sort took 1,144 ms in Edgewit 19.11.0, as the text of every document was read. A segment keeps its texts in order, each with a number, so a document whose number is past that of the last hit kept is now left out without reading its text (`search/collect/by_ords.rs`).
