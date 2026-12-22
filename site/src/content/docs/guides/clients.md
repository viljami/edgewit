---
title: Using OpenSearch clients and tools
description: Point OpenSearch clients, log shippers and dashboards at Edgewit.
---

Anything that talks to OpenSearch over its REST API can talk to Edgewit, as long as it sticks to the
[endpoints Edgewit implements](../../reference/compatibility/). Point it at `http://<host>:9200`.

## Things to set

- **No TLS.** Use `http://`, or put a TLS proxy in front. Turn certificate verification off only for a proxy with a
  self-signed certificate, never as a habit.
- **Credentials.** Security is on by default, as in OpenSearch: use Basic with an internal user's name and password
  (see [Authentication](../authentication/)).
- **The first write creates the index** (4.0.0), from its [index template](../../reference/compatibility/) when one
  matches, as in OpenSearch. To have a mistyped name refused instead, say which names a write may create; the first
  pattern that matches decides, and `false` allows none:

  ```bash
  curl -X PUT "http://<host>:9200/_cluster/settings" -H 'Content-Type: application/json' \
    -d '{"persistent": {"action.auto_create_index": "+logs-*,-*"}}'
  ```

  A refused write is a `404` `index_not_found_exception` that names the pattern.
- **Explicit mappings.** Map every field a shipper sends, create the index (or its template) with `"dynamic": true`
  to map new fields as OpenSearch does, or with `"dynamic": false` to keep unmapped fields in `_source` without
  indexing them.
- **Composable templates and ISM only.** Edgewit has composable index templates (`_index_template`), Index State
  Management (`_plugins/_ism`) and component templates (`_component_template`), but no legacy `_template`, ILM or ingest pipelines. Turn off a
  shipper's options that manage those; transform documents in the shipper instead.
- **Templates of log shippers.** The storage settings they send (`index.codec`, `index.translog.*`,
  `index.priority` and [a few more](../../reference/compatibility/)) are accepted and change nothing, so Data
  Prepper's templates apply as they are (3.49.0). Logstash's ECS templates also set
  `index.mapping.total_fields.limit`, which Edgewit does not have yet: remove that setting.
- **Keep an index out of wildcards.** With `"index.hidden": true`, `logs-*` and `_all` skip the index (3.56.0). Its
  name and its aliases still reach it, and so does a request with `expand_wildcards=all`.

  ```bash
  curl -X PUT "http://<host>:9200/logs-archive/_settings" \
    -H 'Content-Type: application/json' -d '{"index.hidden": true}'
  curl "http://<host>:9200/logs-*/_search"                        # skips logs-archive
  curl "http://<host>:9200/logs-*/_search?expand_wildcards=all"   # searches it too
  ```
- **Change a document only if nobody else did.** Read it, then send its `_seq_no` and `_primary_term` back with the
  write (3.50.0). When someone changed it in between, the answer is a `409` and nothing is written: read it again.

  ```bash
  curl "http://<host>:9200/stock/_doc/1"   # "_seq_no": 7, "_primary_term": 1
  curl -X PUT "http://<host>:9200/stock/_doc/1?if_seq_no=7&if_primary_term=1" \
    -H 'Content-Type: application/json' -d '{"left": 4}'
  ```

## Tested with

| Tool | Notes | Example |
|---|---|---|
| `curl` | Works | [Quick start](../../getting-started/quick-start/) |
| `opensearch-py` 3.2 | Works unchanged | [Search from Python](../../blog/example-python-client/) |
| `@opensearch-project/opensearch` 3.10 (JavaScript) | Works unchanged | |
| Fluent Bit 4.1 (`opensearch` output) | Works, with `Suppress_Type_Name On` | |
| Vector 0.64 (`elasticsearch` sink) | Works | [Ship logs with Vector](../../blog/example-vector-logs/) |
| Grafana 13.4 with the OpenSearch data source 2.34 | Dashboards, Explore and alerting; Lucene queries (not PPL) | [Grafana](#grafana) |
| OpenSearch Dashboards 3.10 | Discover, visualizations, TSVB, Timeline, dashboards and saved objects; without the security, SQL and PPL plugins | [OpenSearch Dashboards](#opensearch-dashboards) |

Edgewit refuses query parameters it does not implement, so a tool that always sends an extra parameter fails until
Edgewit accepts it. Other tools (Logstash, Data Prepper) should work for the APIs above but are not tested yet. If you try one, please
[tell us how it went](https://github.com/viljami/edgewit/discussions).

## OpenSearch Dashboards

Run [OpenSearch Dashboards](https://docs.opensearch.org/3.10/dashboards/) 3.10 with its security plugin off and
point it at Edgewit:

```bash
docker run -d --name dashboards -p 5601:5601 \
  -e OPENSEARCH_HOSTS='["http://<host>:9200"]' \
  -e DISABLE_SECURITY_DASHBOARDS_PLUGIN=true \
  opensearchproject/opensearch-dashboards:3.10.0
```

On its first start Dashboards creates its saved-objects index (`.kibana_1`, with the alias `.kibana`) in Edgewit
and migrates it; after that it opens at `http://<host>:5601`. Create an index pattern under **Dashboards
Management**, with your date field as its time field, and Discover lists, filters and highlights your documents.
Visualizations (area, bar, line, pie, metric, gauge, table, tag cloud and the others built on aggregations), TSVB,
Timeline and dashboards work, and every saved object lives in Edgewit.

Edgewit stores a `nested` field as an object, so Dashboards' `nested` queries on saved-object references run on
the whole object list; for saved objects the result is the same. Discover's **Query Workbench** (SQL and PPL),
alerting, anomaly detection and the other plugins need their OpenSearch plugins, which Edgewit does not have.

A test in Edgewit's CI starts this Dashboards in Docker, waits until it is green, saves and loads index patterns,
visualizations and a dashboard, and runs Discover's search, a visualization's aggregation and a Timeline expression
through it.

## Grafana

Install the [OpenSearch data source](https://grafana.com/grafana/plugins/grafana-opensearch-datasource/) and add a
data source with these settings:

- **URL:** `http://<host>:9200`. With auth on, turn on **Basic auth** with the user `edgewit` and the token as the
  password.
- **Index name:** an index, an alias or a pattern such as `logs-*`; **Time field name:** your date field, such as
  `@timestamp`.
- **Version:** leave it to **Get Version and Save**: Edgewit reports OpenSearch 3.10.1, and the data source builds
  its queries for that.
- **Logs:** set the message and level fields if you use Explore's logs view.

**Save & test** should answer "Index OK. Time field name OK." Lucene queries work in dashboards, Explore and alert
rules, with every metric and bucket type the data source offers except `geohash_grid` and `nested`, which need field
types Edgewit does not have. Turn off **PPL**: Edgewit has no PPL endpoint. Scripts in **Moving Function** and
**Bucket Script** may use arithmetic on their variables and `MovingFunctions`, which covers the data source's own
defaults.

A test in Edgewit's CI starts this Grafana and plugin in Docker and runs each query type, a logs query and an alert
rule through it, so a change that breaks Grafana fails the build.
