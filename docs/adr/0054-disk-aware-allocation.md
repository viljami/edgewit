# 0054. Disk-aware allocation: watermarks keep new copies off full disks

Status: accepted. Spec §5 (cluster mode). Builds on ADR 0022 (allocation) and ADR 0024 (rebalancing). Part 1 of
milestone C7 ("disk-aware allocation") of the clustering plan.

## Context

Edgewit placed copies by count alone. A node whose disk was nearly full kept getting replicas until writes failed
there. OpenSearch's disk threshold decider stops that with three watermarks (`cluster.routing.allocation.disk.
watermark.low`, `high` and `flood_stage`, default 85%, 90% and 95% used), measured by the cluster info service
every `cluster.info.update.interval` (30s). Edgewit already accepted and showed those settings, and applied none.

Allocation runs on every node at each Raft apply (ADR 0022), so it may read only the state: the disk usage has to
be in the state, and so do the watermarks.

## Decision

- **The manager measures.** Every `cluster.info.update.interval` the elected manager asks each live data node
  (`/_cluster_internal/disk`) for the size of the file system under its `data_dir` and the bytes free to the
  process, and proposes `Command::Disk` with all answers when they differ from the state's enough to matter: another
  set of nodes, a node at another watermark level, or a node whose free space moved by more than a hundredth of its
  disk. That keeps the log quiet on a steady cluster. A node that does not answer is left out, and fails open.
- **The watermarks travel with the metadata.** The manager's effective settings (transient over persistent over
  default) are parsed into `Metadata.disk`, published like the index metadata, so every node allocates with the
  same values.
- **Allocation honours them,** as OpenSearch's decider: a node past the low watermark gets no new replica and no
  moved copy; past the high watermark not even a new primary. A new primary may go past the low watermark, since it
  starts empty. With the watermarks off, or with one data node, nothing changes.
- **Values and checks are OpenSearch's:** a watermark is a percentage (`85%`), a ratio (`0.85`) or a byte size of
  free space (`50gb`); all three must be of one kind and rise from low to flood stage, with OpenSearch's messages
  (`low disk watermark [..] more than high disk watermark [..]`, `unable to consistently parse ..`). Shares are kept
  in parts per million, so no floating point enters the state.
- **Version gate.** Older nodes cannot read `Command::Disk`, so the manager measures only once every member runs
  3.15.0 or later.

## Consequences

- A cluster no longer fills a nearly full node with replicas: they wait unassigned (`yellow`) until space frees up
  or a node with room joins.
- **Not yet (parts 2 and 3 of C7):** a node past the high watermark keeps its copies (OpenSearch moves them away),
  and the flood stage sets no `index.blocks.read_only_allow_delete` block.
- **Divergences:** the decider does not add the size of the shard being allocated before comparing with the high
  watermark; transient watermark settings apply only while the manager that received them leads; there is no
  `enable_for_single_data_node`.
