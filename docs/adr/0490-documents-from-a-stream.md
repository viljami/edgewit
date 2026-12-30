# 0490: An index that reads its documents from a stream

- Date: 2026-12-29
- Extends: [ADR 0100](0100-segment-replication.md), [ADR 0042](0042-ingest-pipelines.md)

## Context

OpenSearch 3 has pull-based ingestion: an index with `index.ingestion_source.type: kafka` reads the partitions of a topic itself, one for each shard, and refuses writes of
clients. The stream is then what is written ahead, and a slow node falls behind instead of refusing. Edgewit had only the sidecar of [ADR 0030](0030-sidecar-ingestion.md), which nobody
who comes from OpenSearch knows. In OpenSearch it is a plugin beside the core; Edgewit has no plugins of that kind.

## Decision

- **The settings, requests and answers are OpenSearch 3.10.1's:** `index.ingestion_source.*`, `POST /{index}/ingestion/_pause` and `_resume` with `reset_settings`,
  `GET /{index}/ingestion/_state`, `polling_ingest_stats` and the refusal `ingestion_engine_exception`.
- **`edgewit-kafka` reads a partition** with the messages of the crate `kafka-protocol`: Rust only, where a binding to librdkafka would bring C code for every platform. It
  joins no consumer group, as OpenSearch does not. The shard knows where it is.
- **One task for each shard** (`ingestion::reader`) fetches, and writes batches to its own shard whatever the ids are, in the order of the partition. A supervisor
  (`ingestion::readers`) looks twice a second which shards are to have a reader.
- **The write-ahead log stays.** OpenSearch leaves its translog out and reads the stream again after a crash. Here a message counts as read once it is in the log on
  the disk, and `ingestion.json` beside the log says how far that is, at most ten seconds late. What is read twice is written twice, to the same end.
- **A message without `_id` gets one made from its place** in the stream, its time and its content. OpenSearch gives it a new one each time, so a crash leaves duplicates.
- **What the node cannot do is never the message's fault.** With `error_strategy: drop` OpenSearch leaves out a message after three failures of any kind. Edgewit drops a
  message that is wrong, and waits while the disk fails, a block is on or the node is overloaded.
- **An unsupported parameter that keeps the stream safe is refused** when the index is made ([ADR 0492](0492-tls-and-sign-in-to-kafka.md)). Other consumer properties tune OpenSearch's client and change nothing.
- **One node at first.** [ADR 0491](0491-a-stream-in-a-cluster.md) has the cluster. [ADR 0493](0493-documents-from-kinesis.md) has Kinesis.

## Consequences

- Kafka goes straight into an index, without a program between them.
- `_state` answers for wildcards and aliases too, where OpenSearch's answer is empty.
- A clone, split or shrink keeps the documents and reads no stream: it would start from another place than its source is at.
- A snapshot does not have the position. A restored index starts where its settings say, and `_resume` with `reset_settings` puts it elsewhere.
- `num_processor_threads`, `internal_queue_size`, `warmup.*` and `pointer_based_lag_update_interval` are taken and change nothing: a shard writes one batch at a time, and every
  answer of the broker says how far behind the shard is.
