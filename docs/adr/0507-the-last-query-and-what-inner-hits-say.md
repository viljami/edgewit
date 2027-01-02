# 0507: The last query, and what inner hits say

- Date: 2026-12-30
- Extends: [ADR 0117](0117-nested-queries.md), [ADR 0230](0230-more-ways-to-sort-and-match.md) and [ADR 0249](0249-more-like-this.md)

## Context

Three requests were a 400 in Edgewit and an answer in OpenSearch: the query `common`, `explain` and `version` in `inner_hits`, and a stored template in the `collate` of a `phrase` suggester. `common` is deprecated, but saved
searches of old applications still have it, and it was the last query of OpenSearch's core that Edgewit did not know.

## Decision

- **`common` is written as a `bool` on each shard,** as Lucene does it: the rare words as one `must`, the common ones as one `should`. The shard counts in how many of its documents a word is, those deleted but not yet
  merged away included. Everything that a `bool` has, such as `explain`, highlighting and the limit on clauses, then works without code of its own.
- **Inside a `nested` query, any word of a `common` finds candidates.** Which words are common among the objects is known only once they are read.
- **`explain` in `inner_hits` explains the inner query on the object,** in the index in memory that the object is in. For `has_child` and `has_parent` it leaves out the clause that keeps to the relatives of the hit.
- **An object has the version of its document.** It has no sequence number: `seq_no_primary_term` on objects is the 500 that OpenSearch answers.
- **`collapse` in `inner_hits` of a query is read and changes nothing.** OpenSearch does the same: it checks the parameter and does not use it.
- **`collate` reads its template as every other script is read.** A stored one is looked up when a shard checks the suggestions, and the answer is not kept in the request cache.

## Left out

- **Sorting on a range field, and `docvalue_fields` of one.** OpenSearch answers with the bytes it stores, such as `"\u0001\u0085\u0087"` for 5 to 7, or fails: a `docvalue_fields` of an `integer_range` is an
  `array_index_out_of_bounds_exception`, and a sort on a `date_range` a 500 without a reason. `fields` shows ranges as they were written, in both.

## Differences that stay

- A negative `boost` of `common` is refused with the name of the query; OpenSearch writes out all of it.
- A `collate` with a painless script is refused; OpenSearch compiles it as a template.

## Consequences

- Every query of OpenSearch's core has an answer.
- A user for whom fields are masked gets a 403 for `explain` in `inner_hits`, as for that of the search: it names words of the documents.
