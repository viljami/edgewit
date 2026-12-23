# 0190. Edgewit takes Prometheus remote write

Status: accepted. Spec §5 (endpoints). Builds on ADR 0175 (OpenTelemetry metrics).

## Context

Most of what exposes metrics today does so for Prometheus. A Prometheus, or its agent mode on a small device, can send every
sample on by remote write. For OpenSearch that needs Data Prepper's `prometheus` source in between.

## Decision

- **`POST /_prometheus/api/v1/write` and `POST /{index}/_prometheus/api/v1/write` take remote write 1.0:** a
  `prometheus.WriteRequest`, compressed with Snappy (the `snap` crate, Rust only). Version 1.0 is what every Prometheus sends
  unless it is told otherwise; 2.0 is answered with the 415 its specification asks for.
- **The path is under `/_prometheus`,** beside `/_prometheus/metrics` (ADR 0081), with the ending Prometheus itself uses.
- **Samples are stored as OpenTelemetry metrics are:** the same data stream, fields, ids, limits and permissions. The labels are
  `attributes`, and `name` is the series' name as it is. A name that ends in `_total`, `_bucket`, `_count` or `_sum` is a `SUM`,
  every other a `GAUGE`, for remote write 1.0 does not say the type of a series. `serviceName` is the label `service.name`,
  `service_name` or `job`.
- **One sample is one document. The series of a histogram are not put together,** as Data Prepper does. A Prometheus
  spreads its series over parallel requests, so no request is sure to have all of a histogram, and a part of one
  would be stored as if it were whole.
- **`NaN` and infinite samples are left out without a word.** `NaN` marks a series that ended, and the quantile of a summary that
  measured nothing.
- **What can never be stored is a 400, after the rest is stored,** as the specification says: a series without a name, a time
  outside 1970 to 2262, a native histogram, or a document the index refuses. A Prometheus logs the reason and goes on.
- **A busy node answers 503, not 429.** A Prometheus drops the samples of a 429 unless `retry_on_http_429` is set, and sends
  again after any 5xx.

## Consequences

- A sample costs a document, about a hundred bytes on disk. Edgewit suits the metrics of a device or a site, kept
  for weeks, more than those of a large fleet.
- PromQL is not there: the metrics are queried as documents.
- The samples of native histograms are lost, and each request that has one logs a warning at the sender.
