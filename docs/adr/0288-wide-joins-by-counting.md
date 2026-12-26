# 0288. Wide joins by counting

Status: accepted. Spec §4. Extends ADR 0275.

## Context

Since ADR 0275 a join of a million documents goes by the numbers of the ids, and still took three times as long as in OpenSearch 3.10.1. A profile of a `has_parent` that 800,000 children match showed where: a third of the time went to a hit each that could no longer enter the hits, a quarter to a `bool` that asked every document for `match_all` too, and in 1,000 buckets half of the time to sorting pairs of ids and buckets.

## Decision

- **Matches with one score are only counted once the hits are there.** A join without scores gives every match the same score, so the first hits are the best. The rest is read 64 documents at a time and adds to the total alone. It holds for every query with one score, such as a `filter` or a `constant_score`.
- **A `match_all` that nobody reads the score of is left out** of the inner query.
- **Pairs are put in groups by counting:** how many buckets each id has, where each group starts, and then every pair in its place. Before, they were sorted by comparison three times.
- **Few ids are looked up one by one by their numbers too.** A number leads back to its text in the first segment that has it. So many children of a few parents need not read all parents.
- **The numbers of all ids are taken as soon as they cost nothing:** with one segment, or when a search before made them. Until now that took 16,384 matches and a quarter of the ids.
- **A count and one score for each id,** where a sum, a least and a greatest were kept, and only the count when there are no scores: 4 or 8 bytes instead of 16.

Nothing changes on disk or in an answer.

## How it was compared

- The models of ADR 0275 (`search/tests/joined/wide.rs`), and one of 1,200 children of three parents, in one and four segments, before and after the numbers are there.
- Totals of 3,000 documents with 100 deleted, with and without a limit (`search/tests/stopping.rs`).
- 13 searches of the million documents below find as many as on OpenSearch.

## Consequences

A million documents, 200,000 of them parents, one shard, one segment, the best of 12 runs in ms:

| Request | OpenSearch 3.10.1 | 20.1.1 | Now |
|---|---|---|---|
| `has_child`, every child matches | 11 | 38 | 22 |
| `has_child` with `score_mode: sum`, 12,900 parents | 6 | 23 | 6 |
| `has_child`, 815 children match | 4 | 6 | 6 |
| `has_parent`, every parent matches | 11 | 54 | 21 |
| `children` over everything | 16 | 40 | 23 |
| `parent` over everything | 15 | 55 | 34 |
| `children` in each of 1,000 buckets, with an `avg` | 327 | 124 | 97 |
| `parent` in each of 1,000 buckets, with an `avg` | 111 | 185 | 97 |
| `parent` in each of 1,000 buckets, with `terms` | 113 | 348 | 282 |
| `constant_score` on 800,000 documents, all counted | 2 | 24 | 3 |

- The widest joins take twice as long as in OpenSearch, which keeps its numbers of ids from the refresh on.
- What is left of the last `parent` is the `terms` in 1,000 buckets of its own.
