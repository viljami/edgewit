# 0135. Damage inside the write-ahead log is an error

Status: accepted. Spec §3 (D4). Changes ADR 0006 (recovery).

## Context

Recovery stopped at the first WAL record whose CRC did not match, cut the segment there and logged a warning. That is
right for a torn end: the node died in an append, which nobody was told about. It is wrong for a bad sector or a
flipped bit in the middle of the file: every acknowledged write behind it was deleted, and the index opened as if
nothing had happened.

## Decision

- **An append marks its first record** with `"first":true`. An append starts only once the one before it is on disk, so
  a whole marked record behind a damaged one proves that the damaged one was acknowledged.
- **Then the node does not start,** as with every index it cannot recover. The error names the index, the file and both
  offsets. The operator moves the file away to start without its writes, and restores the index from a snapshot if they
  matter. Nothing is cut off.
- **Otherwise the damage counts as a torn end,** as before. An append of many records can reach the disk out of order,
  so whole records of the same append behind a damaged one prove nothing.

## Consequences

- A damaged last append cannot be told from a torn one: its writes are dropped and logged. The same goes for segments
  written by an older release, which have no marks. They are gone after the first commit.
- Older releases ignore the mark, so a downgrade still reads the log.
- The mark costs 13 bytes for each append.
