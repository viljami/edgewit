# 0231. A keyword with `index: false` has a column and no terms

Status: accepted. Spec §4 (mapping parameters). Continues ADR 0112.

## Context

`_fields` is one tantivy field, so its terms and its columns cannot be switched off apart. A `keyword` with `index: false` is
searched through its doc values, as in OpenSearch, yet its terms were written too. They are what a commit takes longest to write: a
refresh of 2,000 values of 10 KB took 2.8 s.

## Decision

- **Its values go to the columns of `_norms`,** the JSON field that has no inverted index and holds the lengths of texts and the vectors
  already. The schema stays as it is, so no index is rebuilt.
- **A reader of a column looks in `_fields`, then in `_norms`.** Sorts, aggregations, ranges and `exists` need no other change.
- **Queries that looked for terms read the dictionary of the column:** `term` and `terms`, `fuzzy`, and `prefix`, `wildcard` and
  `regexp`, which read it already.
- **New indices only.** Their mappings say so (`unindexed: columns`). An index that does not keeps writing terms and finding them.
- **In a cluster, only once every node knows it.** Until then new indices write terms, because an older node would look for them. The cluster waits for 14.6, not for
  the release this ships in: other releases were due first, and a number that is too low would hide values.
- **The `term` suggester finds nothing in such a field,** in old indices too. OpenSearch answers the same.

## Alternatives

- **A JSON field of its own in the schema:** cleaner to name, but an index has the schema it was created with, so every reader would have
  to know two schemas.
- **An `ip` field too:** its values are 32 characters, and their terms cost little.

## Consequences

Release build, one shard, fastest of three refreshes of 2,000 values of 10 KB, and fastest of seven searches of a million documents with
100,000 different values:

| | `index: false` | indexed |
|---|---|---|
| Refresh | 0.08 s | 2.8 s |
| `term` | 3.8 ms | 0.8 ms |
| `terms` with 100 values | 4.7 ms | 1.5 ms |
| `prefix`, 11,110 documents | 4.2 ms | 4.4 ms |

- An index created from a configuration file (`definitions`) writes terms as before.
- A node of an older release does not find these values, so a cluster is not taken back to one.
