# 0492: TLS and sign-in to Kafka

- Date: 2026-12-30
- Extends: [ADR 0490](0490-documents-from-a-stream.md), [ADR 0021](0021-tls.md)

## Context

OpenSearch hands every `index.ingestion_source.param.*` to Kafka's Java client: Java key stores in files on each node, JAAS, and every SASL mechanism. It shows them
all in `GET /{index}/_settings`, the password too. Most brokers outside a test have TLS and users.

## Decision

- **The names and values are those of Kafka's client**, so that settings move over: `security.protocol`, `sasl.mechanism`, `sasl.jaas.config`, `ssl.truststore.*`,
  `ssl.keystore.*`, `isolation.level`.
- **Certificates and keys are PEM in the settings**, which Kafka's client knows too (KIP-651). Every node has them at once. A path would let whoever makes an index have the
  node read a file.
- **`PLAIN`, `SCRAM-SHA-256` and `SCRAM-SHA-512`.** The broker has to show that it knows the password too. Between 4,096 and 100,000 rounds of hashing are taken.
- **TLS is rustls with ring** (ADR 0021). The certificate must name the host.
- **What is not supported is a 400**: a security property that goes unheard would leave a stream open.
- **The password and the private key are write-only.** No answer, snapshot or log has them. An index without them can be made, so that a snapshot restores, and says in
  the log what it misses.
- **`read_committed`** leaves out the batches of the producers whose transactions the broker names as given up, until the mark that ends each.

## Not chosen

- **Java key stores:** a format to read for what `keytool` and `openssl` turn into PEM.
- **Kerberos, OAuth and AWS IAM:** each is a protocol of its own. They come when someone needs them.
- **A key store of Edgewit's own for the secrets:** the settings change at run time and reach every node already, and `data_dir` can be encrypted (ADR 0160).

## Consequences

- Who reads the settings to write them back has to add the password.
- The audit log has the request that set them, as OpenSearch's has, unless `log_request_body` is off.
- An index template shows a password that it is given. The guide says to leave it out there.
