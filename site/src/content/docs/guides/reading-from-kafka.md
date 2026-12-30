---
title: Reading from Kafka
description: An index that reads its documents from a Kafka topic by itself, with the settings and requests of OpenSearch's pull-based ingestion.
---

An index can read a [Kafka](https://kafka.apache.org/) topic by itself (35.1.0). Nothing runs between the two, and a busy
Edgewit falls behind for a while instead of refusing documents. The settings, requests and answers are those of OpenSearch's
[pull-based ingestion](https://docs.opensearch.org/latest/api-reference/document-apis/pull-based-ingestion/).

It works on a single node and in a [cluster](#in-a-cluster), also with a Kafka that has [TLS and users](#tls-and-sign-in).
Is your data in Amazon Kinesis? See [Reading from Amazon Kinesis](../reading-from-kinesis/).

## Make the index

```bash
curl -X PUT localhost:9200/orders -H 'Content-Type: application/json' -d '{
  "settings": {
    "index.number_of_shards": 3,
    "index.number_of_replicas": 0,
    "index.replication.type": "SEGMENT",
    "index.ingestion_source.type": "kafka",
    "index.ingestion_source.pointer.init.reset": "earliest",
    "index.ingestion_source.param.topic": "orders",
    "index.ingestion_source.param.bootstrap_servers": "kafka:9092"
  },
  "mappings": {"properties": {"customer": {"type": "keyword"}, "total": {"type": "double"}}}
}'
```

Shard 0 reads partition 0, shard 1 partition 1, and so on. Give the index as many shards as the topic has partitions:
a partition without a shard is not read.

A document stays in the shard whose partition it came from, whatever its id is. So send all messages about one document to one partition,
by giving them the same key. And look a document up by its id with a search, such as `{"query": {"ids": {"values": ["1042"]}}}`:
`GET /orders/_doc/1042` asks only the shard that the id would belong to in an ordinary index. OpenSearch does the same.

Send it a document:

```bash
echo '{"_id":"1042","_source":{"customer":"Ada","total":12.5}}' |
  kafka-console-producer.sh --bootstrap-server kafka:9092 --topic orders
```

A second later a search finds it. Clients cannot write to such an index: `_doc`, `_bulk` and the others answer 400,
`ingestion_engine_exception`.

## TLS and sign-in

The parameters are those of Kafka's own client. This index checks the brokers' certificates and signs in:

```json
{
  "index.ingestion_source.param.security.protocol": "SASL_SSL",
  "index.ingestion_source.param.sasl.mechanism": "SCRAM-SHA-512",
  "index.ingestion_source.param.sasl.jaas.config": "org.apache.kafka.common.security.scram.ScramLoginModule required username=\"edgewit\" password=\"changeme\";",
  "index.ingestion_source.param.ssl.truststore.type": "PEM",
  "index.ingestion_source.param.ssl.truststore.certificates": "-----BEGIN CERTIFICATE----- ... -----END CERTIFICATE-----"
}
```

| Parameter | |
|---|---|
| `security.protocol` | `PLAINTEXT` (the default), `SSL`, `SASL_PLAINTEXT` or `SASL_SSL`. |
| `sasl.mechanism` | `PLAIN`, `SCRAM-SHA-256` or `SCRAM-SHA-512`. |
| `sasl.jaas.config` | The user and the password. With `PLAIN` the module is `org.apache.kafka.common.security.plain.PlainLoginModule`. |
| `ssl.truststore.certificates` | The certificates that vouch for the brokers, as PEM. Without it, those that the system trusts. |
| `ssl.keystore.certificate.chain`, `ssl.keystore.key` | The index's own certificate and its private key, as PEM, for brokers that ask for one. |

**Edgewit does not show the password and the private key again.** `GET /orders/_settings`, the cluster state and snapshots leave them out, so set
them again after a restore. They are in the data directory, which you can [encrypt](../encryption/), and an index template shows
what it is given: put them in the index, not in a template. The [audit log](../audit-logs/), if it is on, has the bodies
of requests, these too, unless `log_request_body` is `false`.

Set `sasl.jaas.config` with `PUT /orders/_settings` when the password changes. The index tries it within ten seconds.

## What a message says

With the `mapper_type` `default`, a message is an envelope:

| Field | |
|---|---|
| `_source` | The document. |
| `_id` | Its id, a text. Without one, Edgewit makes it from the place and the content of the message, so that reading it again writes the same document. |
| `_op_type` | `index` (the default), `create` or `delete`. |
| `_version` | A number as a text. The document is only written when it is newer than the one that is there. |

Are your messages plain documents? Take another mapper:

- **`raw_payload`**: the message is the document. Its id is `<shard>-<offset>`.
- **`field_mapping`**: the message is the document, and fields of it say the rest. They are taken out of the document.

```json
{
  "index.ingestion_source.mapper_type": "field_mapping",
  "index.ingestion_source.mapper_settings.id_field": "order_id",
  "index.ingestion_source.mapper_settings.version_field": "changed_at",
  "index.ingestion_source.mapper_settings.op_type_field": "event",
  "index.ingestion_source.mapper_settings.op_type_field.delete_value": "cancelled"
}
```

The `index.final_pipeline` of the index runs on each document, and may change its fields or drop it. It may not move it to another
index, or change its `_id`. The `default_pipeline` does not run, as in OpenSearch.

## See where it is

```bash
curl 'localhost:9200/orders/ingestion/_state?pretty'
```

Each shard says what it does (`poller_state`), and the offset of the last message it took (`batch_start_pointer`). A
`poller_state` of `NONE` means that the shard has not found its partition: the log of Edgewit says why, and the shard looks
again every ten seconds.

`GET /orders/_stats?level=shards` counts under `polling_ingest_stats`: `pointer_based_lag` is how many messages the
shard is behind, `lag_in_millis` how old the message is that it took last.

## Pause, and go on from elsewhere

```bash
curl -X POST localhost:9200/orders/ingestion/_pause
curl -X POST localhost:9200/orders/ingestion/_resume
```

A pause outlives a restart. A paused index can go on from another offset or time (in milliseconds since 1970) of any shard:

```bash
curl -X POST localhost:9200/orders/ingestion/_resume -H 'Content-Type: application/json' -d '{
  "reset_settings": [{"shard": 0, "mode": "offset", "value": "1000"}]
}'
```

A write block (`index.blocks.write`) halts the index too, until it is lifted.

## In a cluster

The node with the primary of a shard reads its partition. It writes each document to the replicas as well, and tells them how far it has
read. When that node is lost, the replica that takes over reads on from there: no message is lost, and none is doubled.
`_state` names the `node` that reads each shard, and any node takes every request on this page.

- Give the index a replica. Without one, a lost node takes the documents of its shards with it.
- While you upgrade a cluster from a version before 35.1.0, such an index cannot be made. It can once every node has the new version.

## When something fails

`index.ingestion_source.error_strategy` says what becomes of a message that cannot be indexed, such as one with a text for a
number:

- **`drop`** (the default) leaves it out and counts it in `polling_ingest_stats`.
- **`block`** tries it again every two seconds, and nothing behind it is read. Change the strategy or go on from the next offset to get past it.
  At a message that is no JSON at all, the shard pauses.

A failure of Edgewit itself, such as a full disk, is never the message's fault: the shard waits and tries again.

**After a crash** a shard reads on from where it was at most ten seconds before. Messages that it reads twice are
written twice to the same documents, so none is lost and none is doubled.

**When the offset is gone**, because Kafka deleted old messages meanwhile, the shard pauses. Set
`index.ingestion_source.param.auto.offset.reset` to `earliest` or `latest` to have it go on there by itself.

## The settings

All start with `index.ingestion_source.`. Those marked with a star change on an open index.

| Setting | Default | |
|---|---|---|
| `type` | `none` | `kafka`, or [`kinesis`](../reading-from-kinesis/) |
| `param.topic`*, `param.bootstrap_servers`* | | The topic, and `host:port` of brokers, separated by commas. |
| `param.auto.offset.reset`* | | See [above](#when-something-fails). |
| `pointer.init.reset` | `latest` | Where a new index starts: `earliest`, `latest`, `reset_by_offset` or `reset_by_timestamp`. |
| `pointer.init.reset.value` | | The offset, or the time in milliseconds since 1970. |
| `error_strategy`* | `drop` | `drop` or `block` |
| `mapper_type`, `mapper_settings.*` | `default` | See [above](#what-a-message-says). |
| `param.isolation.level`* | `read_uncommitted` | `read_committed` leaves out messages of Kafka transactions that were given up, and waits for those that still run. |
| `param.security.protocol`*, `param.sasl.*`*, `param.ssl.*`* | | See [above](#tls-and-sign-in). |
| `poll.max_batch_size`* | `1000` | The most messages to write at once. |
| `poll.timeout`* | `1000` | How many milliseconds a broker waits for a message before it answers, at most 5000. |

`num_processor_threads`, `internal_queue_size`, `warmup.*` and other Kafka consumer properties are taken and change nothing.
Security properties that Edgewit does not have are refused: other `sasl.*` such as Kerberos and OAuth, Java key stores (`JKS`, `PKCS12`),
files (`ssl.truststore.location`), a private key with a password, and an empty `ssl.endpoint.identification.algorithm`, which would trust any host.

## Good to know

- `index.replication.type` must be `SEGMENT`, as in OpenSearch.
- A [snapshot](../backups/) has the documents, not the offsets. A restored index starts where `pointer.init.reset` says: pause it, and
  have it go on from the offset you want.
- An index made with `_clone`, `_split` or `_shrink` has the documents and reads no topic.
