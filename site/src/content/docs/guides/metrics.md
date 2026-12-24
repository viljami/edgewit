---
title: Metrics from devices
description: Send OpenTelemetry and Prometheus metrics straight to Edgewit, with no Data Prepper or Logstash in between.
---

Edgewit takes metrics from anything that speaks [OpenTelemetry](https://opentelemetry.io/) (10.0.0), and from a
[Prometheus](#from-a-prometheus) (10.0.0). Each measurement
becomes a document that you search, aggregate and chart like any other. OpenSearch needs Data Prepper for this, a service
of its own.

## From an application

Every OpenTelemetry SDK reads the same environment variables. Point them at Edgewit:

```sh
export OTEL_SERVICE_NAME=greenhouse
export OTEL_METRICS_EXPORTER=otlp
export OTEL_EXPORTER_OTLP_PROTOCOL=http/protobuf
export OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:9200/_otlp
export OTEL_EXPORTER_OTLP_HEADERS="Authorization=Basic%20$(printf %s "admin:$EDGEWIT_PASSWORD" | base64 -w0)"
```

The SDK adds `/v1/metrics` to the endpoint. On a device, use a [user of its own](#a-user-that-only-sends) instead of
`admin`, and HTTPS.

If your application sends traces and logs as well, set these for metrics only, with
`OTEL_EXPORTER_OTLP_METRICS_ENDPOINT=http://localhost:9200/_otlp/v1/metrics`, `OTEL_EXPORTER_OTLP_METRICS_HEADERS` and
`OTEL_EXPORTER_OTLP_METRICS_PROTOCOL`. Edgewit takes neither traces nor logs this way.

## From a Collector

```yaml
exporters:
  otlphttp/edgewit:
    metrics_endpoint: http://localhost:9200/_otlp/v1/metrics
    headers:
      Authorization: "Basic ${env:EDGEWIT_BASIC_AUTH}"

service:
  pipelines:
    metrics:
      receivers: [hostmetrics]
      exporters: [otlphttp/edgewit]
```

`EDGEWIT_BASIC_AUTH` is `user:password` in Base64.

## From a Prometheus

Add this to `prometheus.yml` (10.0.0):

```yaml
remote_write:
  - url: http://localhost:9200/_prometheus/api/v1/write
    basic_auth:
      username: sender
      password_file: /etc/prometheus/edgewit-password
```

On a small device, `prometheus --agent` scrapes and sends, and keeps nothing itself. While Edgewit is away, a Prometheus
holds the samples for about two hours and sends them when it is back.

Every sample is a document, with its labels under `attributes`:

- A name that ends in `_total`, `_bucket`, `_count` or `_sum` is a `SUM`, any other a `GAUGE`.
- `serviceName` is the label `service_name`, or else `job`.
- `NaN` and infinite values are left out.
- Native histograms are not stored: keep the classic ones, which Prometheus scrapes by default.
- Remote write 1.0 is what a Prometheus sends by default. 2.0 is refused with a 415.

To send less, drop series with
[`write_relabel_configs`](https://prometheus.io/docs/prometheus/latest/configuration/configuration/#remote_write).

## With curl

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X POST localhost:9200/_otlp/v1/metrics -H 'content-type: application/json' -d '{
  "resourceMetrics": [{
    "resource": {"attributes": [{"key": "service.name", "value": {"stringValue": "greenhouse"}}]},
    "scopeMetrics": [{"metrics": [{
      "name": "temperature", "unit": "Cel",
      "gauge": {"dataPoints": [{"asDouble": 21.5, "attributes": [{"key": "room", "value": {"stringValue": "north"}}]}]}
    }]}]
  }]
}'
```

## What is stored

The metrics are in the [data stream](../ingestion/#data-streams) `metrics-otel-v1`, which the first request creates:

```json
{
  "@timestamp": "2026-12-23T14:26:40.123456789Z",
  "time": "2026-12-23T14:26:40.123456789Z",
  "name": "temperature",
  "unit": "Cel",
  "kind": "GAUGE",
  "value": 21.5,
  "serviceName": "greenhouse",
  "attributes": {"room": "north"},
  "resource": {"attributes": {"service.name": "greenhouse"}}
}
```

| Kind | Fields besides the common ones |
|---|---|
| `GAUGE` | `value` |
| `SUM` | `value`, `isMonotonic`, `aggregationTemporality` |
| `HISTOGRAM` | `count`, `sum`, `min`, `max`, `explicitBounds`, `bucketCountsList`, `buckets` (`min`, `max` and `count` of each that holds something) |
| `EXPONENTIAL_HISTOGRAM` | `count`, `sum`, `min`, `max`, `scale`, `zeroCount`, `positive`, `negative`, `positiveBuckets`, `negativeBuckets` |
| `SUMMARY` | `count`, `sum`, `quantiles` |

These are the fields of Data Prepper's `metrics-otel-v1`, so what you build on them works with an OpenSearch behind Data
Prepper too. Times keep their nanoseconds.

The mean temperature of each room, per hour:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" localhost:9200/metrics-otel-v1/_search -H 'content-type: application/json' -d '{
  "size": 0,
  "query": {"term": {"name": "temperature"}},
  "aggs": {"rooms": {"terms": {"field": "attributes.room"}, "aggs": {
    "hours": {"date_histogram": {"field": "@timestamp", "fixed_interval": "1h"}, "aggs": {"mean": {"avg": {"field": "value"}}}}
  }}}
}'
```

## Another index, or a mapping of your own

- `/{index}/_otlp/v1/metrics` writes to that index, alias or data stream. For an SDK, that is
  `OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:9200/greenhouse/_otlp`.
- For a Prometheus it is `/{index}/_prometheus/api/v1/write`.
- A name that does not exist becomes a data stream. Its mapping comes from your
  [index template](../ingestion/#data-streams) when one matches the name, and otherwise from one that Edgewit
  stores as `edgewit-metrics-<name>`.
- `?pipeline=` runs an ingest pipeline over the documents, and `index.default_pipeline` works too.

## Keep a month

Metrics never stop coming, so give the stream an end. This policy starts a new index every day or at 1 GB, and deletes each
30 days later:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_plugins/_ism/policies/metrics -H 'content-type: application/json' -d '{
  "policy": {
    "description": "A month of metrics",
    "default_state": "hot",
    "states": [
      {
        "name": "hot",
        "actions": [{"rollover": {"min_index_age": "1d", "min_size": "1gb"}}],
        "transitions": [{"state_name": "gone", "conditions": {"min_rollover_age": "30d"}}]
      },
      {"name": "gone", "actions": [{"delete": {}}], "transitions": []}
    ],
    "ism_template": {"index_patterns": ["metrics-otel-v1"], "priority": 1}
  }
}'
```

If the stream is there already, add it with `POST /_plugins/_ism/add/metrics-otel-v1` and `{"policy_id": "metrics"}`. To keep
a disk from filling up, [limit the space](../ingestion/#keep-a-disk-from-filling-up) instead of the days.

## A user that only sends

```sh
curl -u "admin:$EDGEWIT_PASSWORD" -X PUT localhost:9200/_plugins/_security/api/roles/metrics_sender -H 'content-type: application/json' -d '{
  "cluster_permissions": ["indices:data/write/bulk"],
  "index_permissions": [{"index_patterns": ["metrics-otel-v1"], "allowed_actions": ["indices:data/write/bulk*", "indices:data/write/index", "indices:admin/create"]}]
}'
```

Give the role to a user as in [Users and roles](../users-and-roles/).

## What an answer means

For OpenTelemetry:

| Answer | Meaning |
|---|---|
| 200 | Everything is stored and durable, but for the points that `partial_success` counts, with the reason of the first |
| 429, 503 | Busy or starting. Clients send the request again by themselves |
| 400, 413, 415 | Not OTLP, larger than `limits.max_body_bytes`, or neither protobuf nor JSON |
| 400 with "takes more than 262144 bytes" | One data point, or the attributes of one resource, scope or metric, are larger than 256 KiB |
| 401, 403 | The credentials or the permissions are wrong |

A request that is sent again stores nothing twice: a document's `_id` is made of what it says.

`partial_success` counts points without a finite value (`NaN`), with buckets that do not match their bounds, and those the
index refuses, as with a `strict` mapping.

A Prometheus gets a 204 when everything is stored, a 503 when it should send the request again, and a 400 when some samples
can never be stored. The others of that request are, and Prometheus logs the reason.
