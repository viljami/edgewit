# 0473: What a search does only once

- Date: 2026-12-29

## Context

Searches had become slower than in 3.43 (issue 884). ADRs and releases since had each added a little work to every request: a look at a setting, a column opened
for each hit, a copy of the mapping. No single change stood out, so benchmarks between two releases did not show it. Profiles of 3.43 and 33.0 on the same
million log lines did.

## Decision

- **The columns of a segment stay open between searches.** Opening a number column reads a line for every 512 documents, and each hit opened one more for its
  `_ignored`. They take at most a twentieth of `indices.breaker.fielddata.limit`; when that is full, all go.
- **Only the columns of segments that a shard still reads are kept.** An open column holds the file of its segment, so a merged segment would otherwise keep its
  disk space. A shard tells which segments it reads after each refresh, and none once it is closed. A scroll or point in time that reads an older segment opens
  its columns each time.
- **Copies of a mapping share its fields.** A search takes the index with its mapping several times: for its rights, its targets and each shard. The copy of 500
  fields is now that of one pointer. A mapping that changes is copied first when a search holds it, so a search keeps the one that it started with.
- **A phrase of common words reads their documents first**, into a set of one bit per document, as `operator: and` does. The first word then leads: most documents
  are passed over by its frequency and the length of the text, without a seek in the postings of the others. A word is read whole only when that costs less than
  those seeks.
- **An aggregation asks for the time once for each block of documents,** not twice.

- **A node at rest holds neither the API reference nor the names of months in other languages.** Each start built the first (7 MB) to
  register the routes, and loaded the second (2 MB) for the first date it wrote. Now a server's routes come without their
  documentation, and the names are read for the first date format that has a locale. The image was at its limit of 32 MB
  at rest (ADR 0174); its heap takes 20 MB now instead of 32. The limits are compared in whole megabytes, so exactly 32 MB passes.

## Left out

- Bounds of whole blocks for phrases, as single terms have them. On the logs nearly every block had a short text that could win, so nothing was skipped.
- Joining the layers that each request passes. They cost about 70 µs a request together, and each is simple on its own.

## Consequences

Medians in ms at one client, of the same machine and data, without the request cache:

| | 3.43 | 33.0 | now |
|---|---:|---:|---:|
| 21 searches on 1 million log lines, against 3.43 (geometric mean) | 1 | 1.20 | 1.03 |
| a phrase of two common words | 12.7 | 14.9 | 10.1 |
| a search over 40 indices with 500 fields each | 2.5 | 5.8 | 1.3 |
| `_count` over them | 2.2 | 6.8 | 0.9 |

- Columns that stay open take memory that was given back after each search before: about 125 KB for each million documents and column.
