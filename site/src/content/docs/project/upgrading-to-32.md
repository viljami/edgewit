---
title: Upgrading to 32.0
description: In Edgewit 32.0, a read-only snapshot repository refuses new snapshots and deletions, wrong settings of a repository are refused, and a node writes snapshots at 40 MB a second by default.
---

Edgewit 32.0 does what the settings of a snapshot repository say, as OpenSearch does. Nothing changes on disk, and in a cluster the nodes can be upgraded one by one.

## Before you upgrade

Look at your repositories:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" 'localhost:9200/_snapshot?pretty'
```

| If one has | Before | Since 32.0 |
|---|---|---|
| `"readonly": "true"` | snapshots were taken and deleted all the same | `cannot create snapshot in a readonly repository`, a 500; so is deleting, cloning and `_cleanup` |
| no `max_snapshot_bytes_per_sec` | as fast as it goes | 40 MB a second on each node |
| a wrong value, such as `"compress": "yes"` | ignored | snapshots, restores and new registrations fail with `failed to create repository`, and `caused_by` says why |

- **A cluster that takes snapshots into a read-only repository** has to register it again without `readonly`. Look also at its snapshot policies and at index policies with a `snapshot` action.
- **A cluster that only restores from it** needs no change. Its policies cannot delete the snapshots of the other cluster any more.
- **If your snapshots must be as fast as before,** register the repository again with `"max_snapshot_bytes_per_sec": "0"`.

## Copies between nodes

A node sends shards to other nodes at 40 MB a second at most, two large ones at a time.
[`indices.recovery.max_bytes_per_sec`](../../guides/clustering/#copies-that-spare-the-cluster) changes that.
