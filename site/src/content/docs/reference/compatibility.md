---
title: OpenSearch compatibility
description: Which OpenSearch APIs Edgewit implements, and the few places where it differs on purpose.
---

Edgewit follows the [OpenSearch 3.10.1 documentation](https://docs.opensearch.org/latest/api-reference/) for every
endpoint it implements: request format, response fields, status codes and error `type` values. `GET /` reports
`3.10.1` with `distribution: "opensearch"`, because clients such as Grafana's OpenSearch data source pick their query
format from it.

Compatibility is tested, not assumed. CI runs each compatibility test against a real OpenSearch 3.10.1 container and
against the Edgewit image, on amd64 and arm64, and a test that fails on OpenSearch is treated as a wrong test.

## Endpoints

| Method and path | OpenSearch API |
|---|---|
| `GET /`, `HEAD /` | Cluster info |
| `GET /_cluster/health` | Cluster health (`green`, or `red` while recovering) |
| `PUT`, `GET`, `HEAD`, `DELETE /{index}` | Create, get, check and delete indices |
| `PUT`, `GET /{index}/_mapping` | Add fields; get mappings |
| `GET /_cat/indices` | List indices (`?format=json` too) |
| `PUT`, `POST /{index}/_doc/{id}`, `POST /{index}/_doc` | Index a document |
| `PUT`, `POST /{index}/_create/{id}` | Create only; `409` if it exists |
| `GET`, `HEAD`, `DELETE /{index}/_doc/{id}` | Get (real-time), check and delete a document |
| `POST /{index}/_update/{id}` | Partial update: `doc`, `upsert`, `doc_as_upsert`, `detect_noop` |
| `POST /_bulk`, `POST /{index}/_bulk` | `index`, `create`, `update` and `delete` actions |
| `GET`, `POST /{index}/_search` | Search |
| `GET`, `POST /{index}/_count` | Count |
| `POST /_refresh`, `POST /{index}/_refresh` | Refresh |

Index paths take comma lists, `*` wildcards and `_all`, as in OpenSearch. The full, generated list with parameters
is in the [API reference](../../api/).

## Field types

`keyword`, `text`, `long`, `integer`, `short`, `byte`, `double`, `float`, `boolean`, `date` (with the built-in
formats `strict_date_optional_time`, `date_optional_time`, `strict_date_time`, `epoch_millis` and `epoch_second`), and
`object`, flattened to dotted paths. `text` fields may have sub-fields, such as a `keyword` under `request.raw`.

## Queries

- **Structured:** `match_all`, `term`, `terms`, `range` (`gt`, `gte`, `lt`, `lte`, date math such as `now-7d`,
  `format`), `exists`, `ids` and `bool` (`must`, `should`, `must_not`, `filter`).
- **Full text:** `match`, `match_phrase`, `multi_match`, `prefix` and `wildcard`, BM25-scored as OpenSearch scores
  them, with the `standard`, `simple`, `whitespace`, `keyword` and `stop` analyzers.
- **Paging and sorting:** `from`/`size`, `sort` by field, `_doc` or `_score`, `search_after`, `_source` filtering and
  `track_total_hits`.

## Aggregations

Bucket: `terms`, `histogram`, `date_histogram`, `range`. Metric: `avg`, `min`, `max`, `sum`, `stats`,
`value_count`, `percentiles`, `cardinality`. Buckets can hold sub-aggregations.

## Documented differences

Each of these is a deliberate choice, and each answers with OpenSearch's own error shape when it refuses something.

| Area | OpenSearch | Edgewit |
|---|---|---|
| Default `dynamic` mapping | `true` | `strict`: unmapped fields are rejected. `false` keeps them in `_source` unindexed; `true` is refused. `GET /{index}/_mapping` always shows `dynamic` |
| Shards | any `number_of_shards` | `1` only; replicas are stored and reported, never created |
| Failed `_bulk` | refuses all of it | keeps the batches written before the failure (a batch is 1000 operations or 4 MiB), because bodies are streamed |
| `cardinality` | approximate past 3000 values | exact |
| `terms` across indices | may report a count error bound | exact counts, `doc_count_error_upper_bound` is always 0 |
| Errors | include `caused_by` from the JVM parser | leave `caused_by` out; malformed JSON gets Edgewit's own message |
| Unknown route or method | a plain string error | the structured error shape, with OpenSearch's wording in `reason` |
| Filtered `_source` | keys in document order | keys sorted |

## Not supported yet

Refused with a 400 that says so: `fuzziness`, custom and language analyzers, `multi_match` types `cross_fields`,
`phrase_prefix` and `bool_prefix`, scoring `rewrite` for `prefix` and `wildcard`, `query_string`, scripts, ingest
pipelines, aliases (other than an empty `aliases: {}`), templates, and the `ip`, `nested` and `geo_point` types.
See the [roadmap](../../project/roadmap/).
