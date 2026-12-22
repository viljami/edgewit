# 0126. A full disk loses no acknowledged write

Status: accepted. Spec §3 (D1, D2, D5). Changes ADR 0006 (write path, refresh, recovery).

## Context

Two bugs lost acknowledged documents after a disk had been full, both found by breaking the code on purpose and
seeing every test still pass:

- **Behind a torn WAL record.** A write that failed on a full disk left part of its record in the WAL segment. With
  space back, later writes went behind it and were acknowledged. Recovery stops at the torn record, so a crash before
  the next refresh lost all of them.
- **In a refresh after a failed one.** A failed tantivy commit takes its writer, and every write since the last commit,
  with it. The next refresh found no writer, took that for "nothing to commit", cleared the live map and removed the
  WAL. Every document written since the last successful refresh was gone, without a crash and without an error.

The crash tests kill the process, which keeps the page cache, so they pass without any fsync at all.

## Decision

- **A failed append is cut off.** The WAL remembers the length of its whole records and truncates the segment to it,
  at once or before the next append. While that fails, appends fail.
- **The store says when it lost writes, and the shard indexes them again** from its live map before the next commit.
  The WAL goes only behind a commit that succeeded (D5). A refresh on a full disk goes on failing, and nothing is lost.
- **A write that is in the WAL is acknowledged,** also when tantivy does not take it: the next refresh indexes it.
  Before, it answered 500 but came back after a crash.
- **New directories are synced into their parents.** POSIX lets a synced file vanish with its new directory otherwise.
- **The tests see the calls, not only their effect.** `crates/edgewit/tests/disk` preloads a small library into the
  node that writes down each write, sync, rename and removal, and can fail writes with `ENOSPC`. After every
  acknowledgement nothing may be left unsynced, and a WAL segment may go only after its commit's sync.

## Consequences

- After a failed commit the next one indexes everything since the last successful one again, at most 64 MiB of WAL.
- Creating an index syncs up to three more directories.
- The preloaded library sees the C library's calls only. tantivy's `meta.json` is renamed with a direct system call, so
  the test watches the sync of its directory that follows.
