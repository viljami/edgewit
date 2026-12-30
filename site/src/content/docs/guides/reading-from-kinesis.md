---
title: Reading from Amazon Kinesis
description: An index that reads its documents from an Amazon Kinesis data stream by itself, with the settings of OpenSearch's pull-based ingestion.
---

An index can read an [Amazon Kinesis](https://docs.aws.amazon.com/streams/latest/dev/introduction.html) data stream by itself
(35.1.0), as it can [read a Kafka topic](../reading-from-kafka/). The settings are those of OpenSearch's
[pull-based ingestion](https://docs.opensearch.org/latest/api-reference/document-apis/pull-based-ingestion/).

This page has what is different with Kinesis. The rest is the same for both, and is on the page about Kafka:
[what a message says](../reading-from-kafka/#what-a-message-says), [where the index is](../reading-from-kafka/#see-where-it-is),
[pausing](../reading-from-kafka/#pause-and-go-on-from-elsewhere), [clusters](../reading-from-kafka/#in-a-cluster) and
[failures](../reading-from-kafka/#when-something-fails).

## Make the index

```bash
curl -X PUT localhost:9200/orders -H 'Content-Type: application/json' -d '{
  "settings": {
    "index.number_of_shards": 2,
    "index.number_of_replicas": 0,
    "index.replication.type": "SEGMENT",
    "index.ingestion_source.type": "kinesis",
    "index.ingestion_source.pointer.init.reset": "earliest",
    "index.ingestion_source.param.stream": "orders",
    "index.ingestion_source.param.region": "eu-north-1",
    "index.ingestion_source.param.access_key": "AKIDEXAMPLE",
    "index.ingestion_source.param.secret_key": "changeme"
  },
  "mappings": {"properties": {"customer": {"type": "keyword"}, "total": {"type": "double"}}}
}'
```

Shard 0 of the index reads the first shard of the stream, shard 1 the second, and so on, as `aws kinesis list-shards` names them.
Give the index as many shards as the stream has.

Send it a document:

```bash
aws kinesis put-record --stream-name orders --partition-key 1042 --cli-binary-format raw-in-base64-out \
  --data '{"_id":"1042","_source":{"customer":"Ada","total":12.5}}'
```

## The parameters

All start with `index.ingestion_source.param.` and change on an open index.

| Parameter | |
|---|---|
| `stream`, `region` | The name of the stream, and where it is. |
| `access_key`, `secret_key` | The keys of a user that may `kinesis:DescribeStream`, `kinesis:GetShardIterator` and `kinesis:GetRecords`. |
| `endpoint_override` | Another address of the service, such as `http://localhost:4566` for a stand-in on your machine. |

**Edgewit does not show the secret key again**: `GET /orders/_settings`, the cluster state and snapshots leave it out. Set it again
after a restore, and when it changes:

```bash
curl -X PUT localhost:9200/orders/_settings -H 'Content-Type: application/json' -d '{
  "index.ingestion_source.param.secret_key": "changeme-too"
}'
```

Edgewit does not use roles or the keys of the machine that it runs on. OpenSearch does not either.

## Sequence numbers

Records of Kinesis have sequence numbers where messages of Kafka have offsets. They are what `_state` shows, what `reset_by_offset`
and the `mode` `offset` of [`_resume`](../reading-from-kafka/#pause-and-go-on-from-elsewhere) take, and part of the ids that the mapper `raw_payload` makes:

```json
{"reset_settings": [{"shard": 0, "mode": "offset", "value": "49590338271490256608559692538361571095921575989136588898"}]}
```

## When the stream is split or merged

Kinesis closes the shards that it splits or merges, and adds new ones behind the last. Each shard of the index reads its own to the end. The new ones
are read if the index has shards for them: for a stream of two shards, one of which is split, that is an index of four. A shard of the index that waits
for one to come looks every ten seconds.

Has the index too few? Make another one with enough shards that reads the stream from the start, and search that one
from then on.

## Good to know

- Kinesis does not say how many records are left, so `pointer_based_lag` is always 0. Watch `lag_in_millis`: how old the record is
  that the shard took last, or 0 when it has them all.
- A shard of a stream answers five requests for records in a second, to all its readers together. Edgewit sends at most four, and one per
  `poll.timeout` when there is nothing new. When Kinesis says that it is too much, the index waits and goes on.
- Kinesis keeps records for 24 hours unless you tell it otherwise. An index that is paused for longer misses some.
- Records that the Kinesis Producer Library packs together (aggregation) are not taken apart. Turn that off in the producer.
