# 0475: Copies read as they are sent

- Date: 2026-12-29
- Changes: [ADR 0022](0022-clustering.md), [ADR 0064](0064-incremental-snapshots.md), [ADR 0468](0468-copies-that-spare-the-cluster.md)

## Context

A primary read every document of a shard into memory before it sent the first part of a copy to a replica, although the copy goes in
parts of 8 MB (ADR 0468). A snapshot did the same before it wrote its first chunk, and a restore before it wrote its first document. A
shard larger than the free memory could end the process, on the small devices Edgewit is for. Writes to the shard waited until all
of it was read.

## Decision

- **A copy is a list of places, not of documents.** `shard::Operations` holds a searcher and, for each document, its `_seq_no` and its
  address in a segment, sorted by `_seq_no`. The segments stay readable while the list is held, also after a merge replaced them. So a
  copy is still the shard at one moment. Deletes, and the documents a replica is taken back to (ADR 0128), are held themselves: there
  are few of them.
- **Each document is read when its turn comes.** The sender holds the part it sends and the next one, which tells it whether this one
  is the last. A snapshot holds the chunk it writes.
- **Writes wait only until the list is made**, except for the last part of a copy, as before.
- **A restore reads four chunks at a time**, each of about 1,024 documents and at most 8 MB.

The parts, the chunks and their order are the same, so nodes of both versions copy to each other, and a snapshot shares its chunks
with older ones.

## Measured

One shard with 100,000 documents of 4 KB (400 MB), on a debug build; the memory is what the process held at its peak on top of what it
held before:

| | before | now |
|---|---:|---:|
| snapshot | 395 MB | 24 MB |
| restore | 147 MB | 61 MB |

A restore also fills the indexing buffer of the new shard.

## Consequences

- The disk space of merged segments is free only once the copy or snapshot that reads them has ended.
- A restore finds a damaged chunk only when it gets there. It already deleted the indices it began when it failed, and still does.
- A snapshot of a release before 3.24.0 has one file for each shard, which is read whole.
