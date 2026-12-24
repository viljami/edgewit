# 0175. Edgewit takes OpenTelemetry metrics itself

Status: accepted. Spec §5 (endpoints).

## Context

A device that measures something sends it with an OpenTelemetry SDK or Collector, or is read by Prometheus. OpenSearch
takes neither: the metrics go through OpenSearch Data Prepper, a Java service that needs more memory than Edgewit.
OpenSearch's 2026 roadmap has metrics as a first-class signal. Elasticsearch 9 has an OTLP endpoint, `/_otlp/v1/metrics`.

## Decision

- **`POST /_otlp/v1/metrics` and `POST /{index}/_otlp/v1/metrics` take OTLP over HTTP,** in protobuf or JSON, plain or
  gzip. The path is Elasticsearch's, so a client is set up with `OTEL_EXPORTER_OTLP_ENDPOINT=http://<host>:9200/_otlp`. No gRPC:
  it needs trailers and a service of its own, and every SDK and the Collector speak HTTP. No logs and no traces.
- **A data point is a document with Data Prepper's field names** (`metrics-otel-v1`, its standard OpenTelemetry format), so a
  query or dashboard made for that pipeline works on both. Three things differ. A field that says nothing (an empty text, a zero
  count of dropped attributes) is left out. So is an empty bucket in `buckets`, each of which would be a `nested` document; the
  counts of all buckets stay in `bucketCountsList`. The buckets of negative numbers lie below zero.
- **The target is a data stream, `metrics-otel-v1` unless the path names another.** If it is missing, no template matches its
  name and `action.auto_create_index` allows it, the request first stores a template for exactly that name,
  `edgewit-metrics-<name>`. It has `ignore_malformed` and `ignore_conflicts` on (ADRs 0162, 0163), because attributes of
  different devices disagree. A template of the user's own always wins.
- **The documents go through the node's own `_bulk`,** made inside the process with the request's user and URL parameters. So
  pipelines, blocks, the shards of a cluster, permissions and audit events mean what they do for any `_bulk`, and there is
  one way to write.
- **`_id` is a hash of the document, written with `create`.** OTLP clients send a request again when they saw no answer. The
  second copy is a conflict, which counts as stored.
- **Answers are OTLP's.** Points that can never be stored are counted in `partial_success` of a 200. If any document
  met a failure that passes, the whole request is answered 429 or 503, and the client sends it again.
- **Limits:** the body, what it unpacks to and the `_bulk` made of it are each held to `limits.max_body_bytes`, and all count
  towards `indexing_pressure.memory.limit`. What a compressed body unpacks to counts as it grows.
- **What is read at once is small.** An empty message takes two bytes in protobuf, less once compressed, and a hundred times that in
  memory: a request of 400 KB stopped a node with 3 GB. So a data point can have 256 KiB, which is a histogram with some 15,000 buckets;
  so can what a resource, a scope, a metric or a Prometheus series says besides the list in it; and a list can have a million
  entries. More is a 400. No more requests are read at the same time than the node has cores.
- **Reading is a crate of its own, `edgewit-metrics`:** a reader of the protobuf wire format in 180 lines, instead of `prost`
  with generated types. It reads a message where it is, so a request costs its bytes and one data point at a time.

## Consequences

- No Data Prepper, Logstash or Collector is needed for metrics. They keep working through `_bulk`.
- The times are `date_nanos` (ADR 0180), so points of the same millisecond keep their order. Aggregations read milliseconds.
- The template of a stream is not changed by later releases; `PUT /_index_template/edgewit-metrics-<name>` changes it.
- The stream grows until an Index State Management policy ends it.
- In a cluster only nodes of this release have the endpoints; the documents can be on any node.
