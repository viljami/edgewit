# 0053. Recovery API: how each shard copy came to be where it is

Status: accepted. Spec §5 (cluster mode) and the API table. Builds on ADR 0023 (recovery), ADR 0051 (delayed
allocation) and ADR 0052 (catch-up recovery). Part 3, the last, of milestone C6 ("survive a reboot") of the
clustering plan.

## Context

After ADR 0051 and ADR 0052 a node that reboots keeps its replicas and gets only what it missed. An operator could
not see that: only the primaries' logs told a catch-up from a whole copy. OpenSearch answers `GET /_recovery` and
`GET /{index}/_recovery` with each shard copy's recovery: its type (`EMPTY_STORE`, `EXISTING_STORE`, `PEER`,
`SNAPSHOT`), its stage, its source and target nodes and how much it copied. Monitoring tools
read it to follow a rolling restart.

## Decision

- **Each node records the peer recoveries it takes as a replica**, in memory, one per shard copy: the source and
  target node, whether it is a catch-up, when the first and the last part arrived, and the operations and bytes
  received. A new recovery of the same copy replaces the record. A record is done once the cluster state has the
  copy in sync or has made it the primary.
- **`GET /_recovery` gathers the records of every live data node** over the transport
  (`/_cluster_internal/recoveries`), and reports for each assigned copy of each open index: a copy with a record as
  `PEER`, a primary without one from its store (`EMPTY_STORE` when its index was created since the answering node
  started, `EXISTING_STORE` otherwise), and a replica without one (its node restarted since) as a finished `PEER`
  recovery from its primary. A node outside a cluster reports every primary from its store, as `_cat/recovery`
  does.
- **Stages:** a running whole copy is `INDEX`, a running catch-up `TRANSLOG`, a finished one `DONE`. A whole copy's
  bytes are counted under `index.size`, as OpenSearch counts copied files; a catch-up's operations under
  `translog`, as OpenSearch counts replayed operations.
- `active_only` leaves out the `DONE` copies; `detailed` is accepted. The security plugin maps both routes to
  `indices:monitor/recovery`.

## Consequences

- A rolling restart can be followed and checked: each returning replica shows as a `PEER` recovery, and its
  `translog` operations show how little it took.
- **Divergences:** records live in memory, so a node that restarts forgets the recoveries it took; Edgewit copies
  documents, not files, so `index.files` is always zero; the store recoveries report no sizes and their times are
  the index creation or node start; a node that does not answer leaves its records out; there is no `SNAPSHOT` type:
  a restored index is reported from a store.
