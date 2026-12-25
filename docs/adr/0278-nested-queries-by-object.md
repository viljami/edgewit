# 0278. Nested queries by object

Status: accepted. Spec §6. Extends ADR 0219 and 0277.

## Context

ADR 0219 answers a `nested` query from columns where each object of a document has one value of a field, or none has any. Which documents that holds for was learned from their `_source`, by the first query after a start. On 200,000 documents with 1,000,899 objects that query took 684 ms, and the next 39. A document whose objects have a gap or two values was read from `_source` by every query, and `match_all`, which reads no field, read all of them: 2,911 ms.

## Decision

- **The columns of objects answer.** Since ADR 0277 each document tells how many objects it has and which values are whose. A query looks at the values of each object, so gaps and lists are as quick as single values, and nothing has to be learned.
- **`minimum_should_match` above 1** is counted on columns too.
- **As before:** a document of more than 64 objects is read from `_source`. So are the objects of a segment with a document written before 19.15.0 or with a value outside of all objects, by the rules of ADR 0219, and those for a user who does not see every field.

## How it was compared

- Nine queries in two score modes, with their inner hits, and sorts by a value of the objects, on 200 random documents whose objects have no value, one or two, against the way of ADR 0219 (`search/nested/tests/columns.rs`).
- The compat tests for `nested`, recorded on OpenSearch 3.10.1, and the queries below.

## Consequences

The same documents, one shard, one segment, in ms:

| Conditions on one object | OpenSearch 3.10.1 | Before | Now |
|---|---|---|---|
| `term` and `range`, the first after a start | 35 | 684 | 56 |
| the same later | 13 | 39 | 40 |
| `match_all` | 16 | 2,911 | 48 |
| `must_not` with `exists`, the first | 6 | 1,640 | 21 |
| two of three `should` clauses | 27 | 1,077 | 39 |

- `function_score` inside `nested` still reads `_source`: 1,118 ms, OpenSearch 10.
