# 0219. Nested queries from columns

- Status: Accepted
- Date: 2026-12-24

## Context

A `nested` query reads the objects of each document that may match from `_source` and searches them in an index in memory
(ADR 0117). On 200,000 documents of five objects each, a `term` and a `range` that together match 23,483 documents took
1,881 ms. OpenSearch 3.10.1, which stores each object as a document, took 9.

The columns of a document already hold the values of all its objects, in the order of `_source`. What they do not hold is
which object a value belongs to.

## Decision

- **One value each tells the place.** When each of a document's objects has exactly one value of a field, the third value
  is the third object's. When no object has any, none of them matches. The query then needs no `_source`.
- **What is so is learned, not stored.** The first query that meets a document reads its `_source` once and remembers two
  bits per field: read, and one value each (`search::nested::aligned::proven`). Segments do not change, so the bits hold
  as long as the segment. They live in memory, at most 16 MB of them. Nothing on disk changes, and no index has to be
  written again.
- **An object is a bit.** Each condition gives a 64-bit mask of the objects that meet it, and `bool` joins the masks. A
  document with more than 64 objects takes the old way.
- **Scores are added up per object** when each clause scores the same for all objects it matches: `constant_score`,
  `range`, `terms`, `exists` and a `term` on anything but text. `match` weighs words by how often they come, which columns
  do not know, so it takes the old way.
- **Each document goes its own way.** Those whose objects have two values or a gap are read as before, and both answers
  are joined.

A hidden document per object, as in OpenSearch, would make every query fast. It would also change what is on disk and make
every index with `nested` fields larger, so it stays open.

## Consequences

- The best of two searches on 200,000 documents of five objects each, one shard, in milliseconds:

  | Conditions on one object | OpenSearch 3.10.1 | Edgewit before | now |
  |---|---|---|---|
  | `term` and `range` | 9 | 1,881 | 44 |
  | two `term`s in `filter` | 3 | 1,278 | 23 |
  | `term` and `must_not` | 4 | 2,330 | 48 |
  | `must_not` alone | 12 | 4,107 | 60 |
  | `term` or `range` in `should` | 6 | 2,835 | 100 |
  | `match` and `range` | 7 | 3,673 | 3,182 |

- The first query on fields that no query met since the start takes about a second there, as it reads each candidate.
- Two bits per document and field: 250 kB per field for a million documents.
- 100 random queries in each of four score modes give the same documents and scores as the old way, on documents with
  missing, double and too many values.
