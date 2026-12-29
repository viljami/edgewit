# 0478: A node whose disk fails leaves the cluster

- Date: 2026-12-29
- Extends: [ADR 0022](0022-clustering.md), [ADR 0127](0127-silent-nodes.md)

## Context

An SD card that is worn out turns read-only, or hangs. The node on it still answered, so it stayed in the cluster: writes to its primaries failed, and the good copies on
other nodes did not take over. OpenSearch 3.10.1 checks for this (`FsHealthService`): a node that cannot write fails the checks of its cluster manager and is removed.

## Decision

- **A node writes a small file in `data_dir` every minute,** brings it to the disk and removes it. The disk has failed when that
  is an error or takes longer than `monitor.fs.health.healthy_timeout_threshold` (60s), also while the check still hangs. The other settings of
  OpenSearch are there too: `….enabled`, `….slow_path_logging_threshold`, and `….refresh_interval` in the configuration.
- **The node itself says that it is unwell,** to the cluster manager, twice a second. The manager leaves it out of the live nodes until it has been quiet for 5 seconds, so its
  shards fail over as if it had ended, and it comes back by itself. A healthy node sends nothing. OpenSearch's manager asks instead; ours hears from the nodes
  through Raft, whose answers have no place for it.
- **A manager that is unwell hands the cluster to another live voter.** An unwell node does not stand for election. Without another voter it stays the manager.
- **A node alone** checks too, and logs what it finds. It answers on, as OpenSearch does.

A node on an older version neither checks nor listens, so nothing waits for the whole cluster to be upgraded.

## Consequences

- A disk that fails is noticed after a minute at most, one that hangs after two.
- An index without replicas has no copy while its node is out, where searches still worked before. OpenSearch does the same;
  `monitor.fs.health.enabled: false` keeps such a node in.
- A node that also failed to write its Raft log takes part again only after a restart.
