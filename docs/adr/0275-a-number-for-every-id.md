# 0275. A number for every id

Status: accepted. Spec §4. Extends ADR 0232.

## Context

`has_child`, `has_parent`, `children` and `parent` join documents by the id of the parent. Each segment has numbers of its own for its ids, so ADR 0232 read the text of each id that a search met and gave it a number, in every search anew. On a million documents, a `has_child` that 800,000 children match took 252 ms; OpenSearch 3.10.1, which builds global ordinals at a refresh, took 13 ms.

## Decision

- **A shard numbers all its ids at once** when a search first joins many documents. The ids of a segment are sorted, so one pass over all segments merges them and keeps a list for each segment: its number of an id to the shard's. A shard of one segment needs no list, as its own numbers do.
- **Kept while the segments stay the same,** in up to 64 MB a node, four bytes for each id of each segment. When they are full, all are forgotten. A refresh that adds a segment makes new lists at the next search that needs them. Nothing is built at a refresh, and nothing changes on disk. `eager_global_ordinals` still changes nothing.
- **Only for many documents:** at least 16,384, and one for every four ids. Fewer are joined by the ids they have, as before, so that a narrow search never pays for all ids. A search learns which it is on the way: its first matches wait until there are enough.
- **More ids are looked up one by one:** 1,024, or one for every 128 documents of the shard if that is more. Beyond that, all documents of the other side are read.
- **Buckets are found by the number of an id,** in a list, where a search in a sorted list found them before.

- **An id without a match joins nothing** (corrected in 20.1.1). The list has a number for it too, so the search counts the matches of each number and leaves out those with none. Until then a `has_parent` over the threshold found every child of the shard, and a `has_child` with `min_children: 0` every parent with few enough children.

## How it was compared

- A model of 5,100 documents in one and in four segments: parents by the count and scores of their children, children by the score of their parent, buckets that lead both ways, ids without a match, and documents written between two searches (`search/tests/joined/wide.rs`).
- The compat tests for `join`, recorded on OpenSearch 3.10.1.

## Consequences

A million documents, 200,000 of them parents, one shard, one segment, the best of 12 runs in ms:

| Request | OpenSearch 3.10.1 | 19.12.0 | Now |
|---|---|---|---|
| `has_child`, every child matches | 13 | 252 | 43 |
| `has_child` with `score_mode: sum`, 12,900 parents | 6 | 25 | 25 |
| `has_child`, 815 children match | 3 | 6 | 7 |
| `has_parent`, every parent matches | 14 | 245 | 56 |
| `has_parent`, 2,800 parents match | 11 | 97 | 13 |
| `children` over everything | 18 | 266 | 45 |
| `children` in each of 1,000 buckets, with an `avg` | 312 | 370 | 122 |
| `parent` in each of 1,000 buckets, with `terms` | 118 | 501 | 363 |

- In a shard of many segments, the first wide search after a refresh reads every id once.
- OpenSearch still answers the widest queries in a third of the time.
