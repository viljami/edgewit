# 0520: The rest of the node statistics

- Date: 2027-01-02
- Changes: [ADR 0505](0505-what-pipelines-and-scripts-did.md), which left out the metrics below

## Context

`GET /_nodes/stats` left out nine sections that OpenSearch 3.10.1 shows, and took `level` without doing anything with it. A
program that reads `transport.rx_count` or `caches.request_cache` of every node found nothing there.

## Decision

Every section but `jvm` is answered, with OpenSearch's keys:

| Section | What it counts |
|---|---|
| `transport` | The requests and answers between nodes on `transport.port`, with the bytes of their bodies; the connections other nodes have open here, and those this node opened |
| `discovery` | The cluster states that came as a whole and as a change, the changes of the Raft log that wait to be applied, and what this node changed as the cluster manager: how often, how long, how often in vain |
| `task_cancellation` | Searches, and parts of searches, that ran on for 10 seconds or longer after `_tasks/_cancel` (`task_cancellation.duration_millis`, `task_cancellation.enabled`) |
| `caches` | The request cache: its bytes, entries, hits, misses and evictions |
| `native_memory` | The memory of the process, in every answer whatever it asks for, as in OpenSearch |
| `shard_indexing_pressure`, `segment_replication_backpressure` | Nothing is refused for these reasons, so their counts are 0 and the first says `enabled: false` |
| `repositories`, `remote_store` | No requests to repositories are counted, and no pinned timestamps fetched: an empty list, and -1 |

`level=indices` and `level=shards` add the statistics of each index or shard to `indices`. They are those of `_stats`, so a
shard has its `routing`, `seq_no` and `shard_path` as there.

## Consequences

- `jvm` stays out. Programs read `jvm.mem.heap_used_percent` as a reason for alarm, and Edgewit has no number that means the same.
- A `level` OpenSearch does not know is a 400 with its sentence. OpenSearch answers with a 200 in which every node failed.
- A node outside a cluster has zeros under `transport` and `discovery`. OpenSearch also counts the states a single node sends to itself.
- `incompatible_diffs` is always 0: the Raft log brings each change after the one before it.
- OpenSearch looks every 5 seconds for searches that run on. Edgewit counts them when they end or when somebody asks, so none is missed between two looks. `task_cancellation.interval_millis` is "not recognized", as in OpenSearch.
- `task_cancellation.duration_millis` below 0 is a 400. OpenSearch 3.10.1 takes it, and then answers each change of the cluster with a 503 (`NotClusterManagerException`) until it restarts.
- For repositories on S3, OpenSearch lists the requests sent to each. Edgewit's list is empty.
