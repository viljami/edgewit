# 0450: Admission control

- Date: 2026-12-28
- Changes: [ADR 0120](0120-indexing-pressure.md), [ADR 0449](0449-search-backpressure.md)

## Context

Search backpressure (ADR 0449) stops searches that run already, and the limit of indexing pressure (ADR 0120) counts bytes. A node whose processors are busy with
many cheap requests is short of neither memory nor places in a queue, so it takes every new request and answers all of them late. OpenSearch's admission control
refuses new work from a percentage of the processors or of the disk's time on. Edgewit refused its settings.

## Decision

- **OpenSearch's settings, texts and numbers.** `admission_control.transport.mode`, one `mode_override` for the processors and one for the disk, four limits of 95 %, and three
  windows `node.resource.tracker.*`. The default mode is `disabled`, as in OpenSearch: an update refuses nothing.
- **A node looks at itself twice a second** (at its disk every five seconds), also when the mode is `disabled`: `GET /_nodes/stats/resource_usage_stats` shows the averages. A use
  that has not filled its window since the start refuses nothing.
- **The check is where a node begins its part**: before a search enters the queue, and before a shard writes its documents. So `_bulk` answers 429 for each document of that
  shard and 200 as a whole, as in OpenSearch.
- **What goes on is let through:** the next page of a scroll, what a replica gets, the writes of a reindex or by-query task on a single node. In a cluster these writes go to
  the shard's node like any other; a refused one is sent again for a minute.
- **One state for the process**, not for each `Node`: the processors and the disk are the machine's.

## Differences that stay

- A search counts once for each node that does a part of it; OpenSearch counts each shard and phase.
- New fields of a refused `_bulk` are in the mapping already: Edgewit maps a batch before it writes the shards. Those of a refused `_doc` or `_update` are not.
- Each use refuses once its own window is full. OpenSearch waits for all of them, two minutes after the start.
- `memory_utilization_percent` is the memory of the process, as a share of the node's; OpenSearch's is that of the Java heap.
- `max_io_utilization_percent` is `-1.0` where the system does not count the disk of the data folder, such as a folder inside of a container's layers. The disk refuses nothing there.
- `admission_control.cluster.admin.cpu_usage.limit` is refused: in OpenSearch it limits what nodes ask their cluster manager about metadata, and an Edgewit node
  answers that from its own copy. So are the settings about native memory: Edgewit has one kind of memory.
