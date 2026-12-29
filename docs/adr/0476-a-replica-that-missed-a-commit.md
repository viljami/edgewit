# 0476: A replica that missed a commit looks for it

- Date: 2026-12-29
- Changes: [ADR 0100](0100-segment-replication.md)

## Context

With `index.replication.type: SEGMENT` the primary tells its replicas of each commit, and each copies the new segments (ADR 0100). When
the message was lost, or the copy failed because the network, the disk or the primary's own merge got in the way, nothing tried again
until the next commit. In an index that got no more writes, searches on that replica showed old documents for good. The writes
themselves were safe: a replica holds each of them in its WAL. A fault test in CI once ended so (issue 854).

## Decision

- **Every 10 seconds each such replica asks its primary for its last commit** and copies what it lacks. A replica that has it
  gets one small answer. Four replicas of a node look at once, and one that is copying already is left alone.
- **The message stays**: it brings a commit to the replicas at once. The look is only for what the message missed.
- Copies that only search already do this with the repository, every 30 seconds (ADR 0144).

## Not chosen

- The primary tries again when a replica answers with an error. It forgets that when it restarts, and it cannot tell a message that
  was lost after it was sent.

## Consequences

- A replica is behind for at most about 10 seconds and the time of the copy, once its primary answers again.
- A cluster at rest sends one small request between nodes for each such replica every 10 seconds.
