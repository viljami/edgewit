# 0493: An index that reads Amazon Kinesis

- Date: 2026-12-30
- Extends: [ADR 0490](0490-documents-from-a-stream.md), [ADR 0491](0491-a-stream-in-a-cluster.md), [ADR 0340](0340-models-over-the-network.md)

## Context

OpenSearch's pull-based ingestion has two sources: Kafka and Amazon Kinesis. A record of Kinesis has no offset but a sequence number: up to 129 digits, with gaps. A place
before the first record has no number at all, and there OpenSearch 3.10.1, as its source has it, stops: an index that starts at an empty shard, or with `latest`, asks for the record
`non-existing-sequence-number`, is refused, and pauses.

## Decision

- **The settings are OpenSearch's:** `index.ingestion_source.type: kinesis` with `param.stream`, `region`, `access_key`, `secret_key` and `endpoint_override`. Everything else of ADR 0490
  and ADR 0491 is the same for both sources: `ingestion::source` is the one place that tells them apart.
- **The JSON API over the HTTP client that is there** (`edgewit_objectstore::http`), signed as other requests to AWS are (`outbound::aws`). Three requests are needed: `DescribeStream`,
  `GetShardIterator` and `GetRecords`. The SDK of AWS would bring many crates for them.
- **A place is what to read next** (`ingestion::Next`): an offset of Kafka, or in Kinesis the oldest record, a time, or a record, itself or after it. `latest` is the
  time at which the index began, so it is the same place after a restart.
- **A shard keeps the name of its stream shard.** OpenSearch counts through the list of Kinesis each time it connects, and the list moves up when a shard that was split is forgotten.
- **What passes is no error:** a reader that is too fast waits, and an iterator that expired is asked for again. OpenSearch pauses the index when one gets through its client.
- **The secret key is write-only**, as the password of Kafka is (ADR 0492).

## Not chosen

- **Enhanced fan-out** (`SubscribeToShard`): it pushes records over HTTP/2 and costs extra. OpenSearch does not have it.
- **Credentials of the machine** (roles, environment): OpenSearch asks for keys in the index. They come when someone needs them.
- **Taking apart the records that the Kinesis Producer Library packs together:** OpenSearch does not either.

## Consequences

- A split or a merge makes new stream shards. The index reads them if it has shards for them, numbered on: a stream of two shards that splits one needs an index of four.
- Kinesis does not say how many records are left, so `pointer_based_lag` is 0. `lag_in_millis` says how late the shard is.
- The reader asks a shard at most four times a second: Kinesis allows five, for all readers together.
