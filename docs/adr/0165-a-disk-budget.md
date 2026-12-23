# 0165. A disk budget as ISM conditions

Status: accepted. Spec §5 (Index State Management). Builds on ADR 0016 (ISM) and ADR 0152 (its actions).

## Context

A small machine has a disk of a fixed size, and logs grow with the traffic. ISM decides by age, documents or the size of
one index, so a busy week fills the disk before "seven days" has passed. At the flood-stage watermark every index stops
taking writes. Deleting the oldest data when a size is reached is among the most wanted features of OpenSearch and
Elasticsearch (index-management issue 44, elasticsearch issue 49392). OpenSearch 3.10.1 has no condition for it.

## Decision

- **Two more transition conditions, no new API.** A budget needs a choice of indices, an order, an action, a view of what
  happened and permissions. A policy has all of them, and an action other than `delete`, such as `snapshot` first, comes
  for free.
- **`max_total_size`**, a size, counts all copies of the indices of one policy on all nodes. From the newest index to the
  oldest, those that no longer fit go on to the next state.
- **`min_free_disk`**, a size or a percentage of the disk, looks at each node's own disk. Where one has less free, the
  oldest indices of the policy with a copy there go on, as many as it takes.
- **Age is the creation date.** It is known for every index and does not move with late documents.
- **Two indices never go:** the one that takes the writes of a data stream or an alias, and the newest of the policy.
  An alias of a single index takes writes without `is_write_index`, so that index stays unless it is `false`.
  Without the second, a policy over plain indices could delete the index a client writes to.
- **An index on its way out counts as freed** for `min_free_disk`, so a slow deletion does not take the next index with it.
  One whose policy failed does not.
- **A `min_free_disk` that is no less than the size of the disk is ignored on that disk**, because no deletion reaches it.
- **The figures are measured when a policy asks**, once for each run of ISM. The manager asks every node; when one does not
  answer, the condition fails the step and nothing is deleted.
- **In a cluster every node must know the conditions** before a policy may have them, as in ADR 0152.

## Consequences

- The budget holds to within one index and one run of ISM (`ism.job_interval_secs`), so the rollover size sets how precise
  it is.
- Other programs' files count for `min_free_disk`: a disk that something else fills costs the policy all its indices but
  the newest.
- Two policies with `min_free_disk` on one disk both give up indices for the same shortage.
- **Divergence:** OpenSearch refuses both conditions with a 400, so such a policy does not move there unchanged.
