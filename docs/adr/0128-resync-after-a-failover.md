# 0128. A replica keeps what it has after a failover

Status: accepted. Spec §5 (cluster mode). Amends ADR 0052 (catch-up recovery) and ADR 0102 (replicas after a
failover). Issue 292. Milestone 1 ships in 5.2.0, milestone 2 in 6.2.0.

## Context

After a failover the new primary copied every other replica whole. That is safe, but on a shard of 1 GB it sends 1 GB
to each replica that already had all but a few writes. Until that ends the new primary is the only copy in sync, so
losing its node as well leaves the shard `red`.

The whole copy is there for one case: the old primary died while sending a write, and that write reached another
replica but not the new primary. The new primary then gives the same `_seq_no` to a different write, and the two
copies no longer agree.

One primary writes one sequence of operations, and a copy refuses an operation that would leave a gap. So two copies
that followed the same primary agree on everything up to the point where the shorter one ends. The new primary only has
to remember where it took over: its next `_seq_no` at that moment, before its first write of its own. Call it the
*start* of the new primary term.

- A replica that ends at or before the start holds nothing the new primary lacks. It needs what was written since.
- A replica that ends after the start holds writes the new primary never got. Those were never acknowledged, because a
  write is acknowledged only once every copy in sync has it. They have to be undone first.

OpenSearch does the same with a global checkpoint that travels with every write. The start of a term needs nothing on
the write path, and it is more exact. Kafka's leader epochs work this way.

## Decision

- **Each copy keeps the starts of the primary terms it has lived through** (the last 64), in `history.json`. A primary
  saves its term's start to disk before its first write or recovery in that term. A replica takes the list from the
  primary with the last part of its recovery.
- **A replica of an older term is caught up from what it holds** when the primary's list holds the replica's term and
  the replica ends at or before the start of the term after it. It gets the documents and deletes since, and nothing
  else.
- **A copy under repair is of no known term** until the last part has arrived, as ADR 0052 says since 4.0.0: a repair
  that is cut short starts again with a whole copy.
- **A replica that ends after that start is taken back to it.** The primary asks which documents the replica wrote or
  deleted from the start on. It first sends how it holds each of those itself: the document as it was, or that there is
  none. Then come its own writes since. Every other document is the same on both, because only a write from the start
  on could have made it differ.
- **It is copied whole, as before, whenever one of these is not certain:** the primary does not know the replica's
  term, the two have no operation in common, the deletes needed are no longer kept on either side, the replica wrote
  more than 10,000 documents from the start on, the copy was under repair, either node runs an older release, or any
  step fails.
- **A primary keeps in memory only the documents it has to send.** Before, a catch-up loaded the whole shard to find
  them. It still reads each segment's stored documents once to learn how new they are, then remembers it.
- **With segment replication, a replica takes segments only from a primary of its own term.** Segments do not say what
  was deleted, so when one arrives before the records of its writes, the replica does not count the deletes in between
  as known until those records arrive.

## What it changes

- **On disk:** one new optional field in `history.json`, `starts`. An older release ignores it. A history without it, as
  an older release leaves it, is caught up only within one primary term, because an older release does not keep its
  term up to date while it is the primary. The WAL, the index files and the cluster state stay as they are.
- **Between nodes:** the starts in the last part of a recovery, one new optional field, `known`, in a replica's answer
  to what it holds, and one new question, `/_cluster_internal/recover/written`. A node of an older release sends
  neither field, does not know the question and is copied whole after a failover, so a cluster can be upgraded node by
  node.
- **On the write path:** one small file write per shard copy when it first takes a write and after each failover, none
  per write.

## Milestones, one pull request each

1. **Replicas that hold nothing extra are caught up** (5.2.0). This covers every failover of an idle shard, and those
   under load where the new primary had received as much as the others. An old primary that comes back is caught up in
   the same way.
2. **Replicas that hold more are taken back** instead of copied (6.2.0). This covers a failover under load, and an old
   primary that died while writing.

## How it is tested

- Unit tests that interrupt a repair after each part, restart copies and fail over in many orders: every copy that
  counts as in sync holds what its primary holds, document by document.
- The `failover` cluster tests, in both replication modes: one where a replica holds a write the new primary lacks, and
  loses that write and no other, and one where `_recovery` shows that the other copies got only the writes they lacked.
- The fault tests of ADR 0108, which compare every copy with what the writers were told.

## Measured

Three nodes on one machine, one shard of 1 GB (100,000 documents of 10 KB) with two replicas. The primary's node is
killed with `kill -9`; it comes back after 200 more writes. "Sent" is everything on the loopback interface.

| | 3.47.0 | With this ADR |
|---|---|---|
| The other replica is in sync, after the new primary took over | 46.8 s, 1,013 MB sent | 9.9 s, 0.3 MB sent |
| The old primary is in sync, after its restart | 46.2 s, 1,014 MB sent | 1.1 s, 0.1 MB sent |

Most of the 9.9 s is the new primary reading its stored documents once, which it then remembers.

## Consequences

- A second node loss right after a failover is much less likely to leave a shard `red`.
- With segment replication, a replica that got its extra writes only in a segment is still copied whole: a segment does
  not say what was deleted.
- Writes to a shard still wait while its replica is caught up, as before, now for far fewer bytes.
- An interrupted catch-up costs a whole copy, where before it went on from where it stopped. That is the safe choice.
- Going back to an older release and forward again is not covered: the older one changes documents without keeping the
  starts. As in OpenSearch, a node is not downgraded in place.

## Not chosen

- **A global checkpoint, as in OpenSearch.** It needs a field in every replicated write and a rule for idle shards, and
  tells the primary less than the start of the term does.
- **Promoting the replica that holds the most.** The manager would have to ask every replica before it promotes one,
  which makes each failover slower and depends on nodes that may be gone.
- **Leaving it as it was.** Safe, but every failover costs the size of the shard for each replica.
