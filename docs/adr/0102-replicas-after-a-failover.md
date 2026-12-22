# 0102. Replicas after a failover

Status: accepted, amended by ADR 0128 (a replica that holds nothing extra is not copied whole). Spec §3 (cluster
mode). Builds on ADR 0023 (replicas), ADR 0052 (catch-up recovery) and ADR 0100 (segment replication).

## Context

A primary sends each write to its replicas one after another and acknowledges it once all have it. When the primary
dies in the middle of that, one replica can hold a write the others do not, and nobody was told the write succeeded.

Failover promoted one in-sync replica and kept the others in sync. When the promoted replica was one that missed the
write, another replica was left holding a write under a sequence number the new primary then gave to a different
document. That replica dropped the new primary's write as one it already had, so an acknowledged write was missing
from it, and the copies never became equal again: a search answered differently by copy, and a later failover to that
replica lost the write for good.

OpenSearch solves this with a global checkpoint and a primary-replica resync: on promotion each replica rolls back to
the checkpoint and the new primary sends what follows.

## Decision

- **A promotion empties the in-sync set.** When a replica takes over, on a lost node or a cancelled primary, the other
  replicas stop counting as in sync. The new primary recovers each of them as it recovers any replica (ADR 0052):
  their primary term differs from its own, so each gets a whole copy of the new primary's shard, and counts as in
  sync again once it has it.
- **A replica refuses another term's writes.** A copy that holds writes of one primary term answers records of
  another term with an error until a recovery has brought it in line. The primary then marks it stale, which leads
  to the same recovery. This closes the window between the promotion and the recovery.
- **`_refresh` waits for segment replicas.** With segment replication, `POST /{index}/_refresh` answers once the
  replicas hold the primary's commit, as `?refresh=true` on a write does, so a search on any copy then sees every
  write so far.
- **A replaced copy is closed to requests that opened it before.** A whole copy removes the replica's files first. A
  request that already held the old copy goes on reading it; a refresh or merge of it does nothing, and a write to it
  is refused, and its index writer is ended before the files go, so nothing of the old copy ends up among the files of
  the new one (amended in 5.1.0; before, a `_refresh` at that moment could answer 500, and the copy itself could fail
  and start again).

## Consequences

- An acknowledged write is on every copy that counts as in sync, also after a failover, in both replication modes.
- Until the other replicas are copied again, the new primary is the only in-sync copy: the shard is `yellow`, and
  losing that node as well leaves it `red` until the node is back.
- Every failover copies the other replicas whole. A resync from a recorded checkpoint, which would send only the
  writes that differ, is left for later.
- After an upgrade, a replica whose writes carry an older primary term than its primary's is refused once, marked
  stale and copied whole.
