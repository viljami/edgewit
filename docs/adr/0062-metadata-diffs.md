# 0062. Metadata diffs

Status: accepted. Spec §5 (cluster mode). Builds on ADR 0022 (Raft cluster state) and ADR 0061 (task queue).
Second part of milestone C9 ("cluster state at scale") of the clustering plan.

## Context

After every metadata change the cluster manager published the whole metadata: every metadata file (the catalog
with every index's settings and mappings, templates, cluster settings, ISM and rollup state, repositories,
pipelines) and every index's shard counts. That is one Raft log entry, replicated to every node and kept in the
log until compaction. Its size grows with the number of indices, so creating one index in a cluster with
thousands of them sent megabytes. OpenSearch publishes cluster state diffs for the same reason.

## Decision

- **`Command::MetadataDiff`.** `edgewit-cluster` gains `state::diff`. `MetadataDiff::between(old, new)` holds
  only what changed:
  - Files: a new file whole, a removed file as removed, and a changed JSON object file as a JSON merge patch
    (RFC 7386) of its previous content. Creating an index sends that index's entry of `catalog.json`. A file
    that is not a JSON object, or whose change a merge patch cannot say (a `null` member, since `null` removes),
    is sent whole.
  - Index shard counts and allocation filters, by uuid; a deleted index as none.
  - The disk watermarks, cluster allocation filters and awareness, only when they changed.
- **Applied the same way everywhere.** Every node applies the diff to the same metadata, so every node holds the
  same files. A patched file is written compactly. Files with the same JSON content count as unchanged, so the
  manager neither publishes nor reloads its catalog for a file that only differs in how it is written.
- **Version gate.** Older nodes cannot read the new command, so the manager publishes the whole metadata until
  every member runs 3.23.0 or later.
- The whole state is still what snapshots of the Raft log, `state.json` and a node that joins receive.

## Consequences

- A metadata change costs a log entry the size of the change, not of the cluster.
- Metadata files on followers, and on the manager after a change, are written compactly.
- Mappings and settings of one index are still sent whole when they change, since the patch's unit is a JSON
  member.
