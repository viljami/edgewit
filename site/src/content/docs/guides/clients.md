---
title: Using OpenSearch clients and tools
description: Point OpenSearch clients, log shippers and dashboards at Edgewit.
---

Anything that talks to OpenSearch over its REST API can talk to Edgewit, as long as it sticks to the
[endpoints Edgewit implements](../../reference/compatibility/). Point it at `http://<host>:9200`.

## Things to set

- **No TLS.** Use `http://`, or put a TLS proxy in front. Turn certificate verification off only for a proxy with a
  self-signed certificate, never as a habit.
- **Credentials.** With [auth](../authentication/) on, use Basic with the user name `edgewit` (or your
  `auth.basic_username`) and the token as the password.
- **Create indices first.** Edgewit never creates an index on write; a write to a missing index is a `404`
  `index_not_found_exception`, as OpenSearch answers with `action.auto_create_index: false`. Create the index, or use
  an [index definition file](../index-definitions/).
- **Explicit mappings.** Map every field a shipper sends, create the index (or its template) with `"dynamic": true`
  to map new fields as OpenSearch does, or with `"dynamic": false` to keep unmapped fields in `_source` without
  indexing them.
- **Composable templates and ISM only.** Edgewit has composable index templates (`_index_template`) and Index State
  Management (`_plugins/_ism`), but no legacy `_template`, component templates, ILM or ingest pipelines. Turn off a
  shipper's options that manage those; transform documents in the shipper instead.

## Tested with

| Tool | Notes | Example |
|---|---|---|
| `curl` | Works | [Quick start](../../getting-started/quick-start/) |
| `opensearch-py` 3.2 | Works unchanged | [Search from Python](../../blog/example-python-client/) |
| Vector 0.64 (`elasticsearch` sink) | Works | [Ship logs with Vector](../../blog/example-vector-logs/) |

Edgewit refuses query parameters it does not implement, so a tool that always sends an extra parameter fails until
Edgewit accepts it. Other tools (Fluent Bit, Logstash, Data Prepper, Grafana's OpenSearch data source, OpenSearch Dashboards) should work
for the APIs above but are not tested yet. If you try one, please
[tell us how it went](https://github.com/viljami/edgewit/discussions).
