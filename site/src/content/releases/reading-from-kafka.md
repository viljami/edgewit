---
version: 35.1.0
---

An index [reads a Kafka topic](../../guides/reading-from-kafka/) or an [Amazon Kinesis stream](../../guides/reading-from-kinesis/) by itself, as in OpenSearch's pull-based ingestion: `index.ingestion_source.*`, and `ingestion/_pause`, `_resume` and `_state`. In a cluster, a replica [reads on](../../guides/reading-from-kafka/#in-a-cluster) when a node is lost. With Kafka it can use [TLS, sign in](../../guides/reading-from-kafka/#tls-and-sign-in) and leave out transactions that were given up
