---
title: Using OpenSearch clients and tools
description: Point OpenSearch clients, log shippers and dashboards at Edgewit.
---

A tool that talks to OpenSearch over its REST API talks to Edgewit too, as long as it uses the
[endpoints Edgewit implements](../../reference/compatibility/). Point it at `http://<host>:9200`, or `https://` when
Edgewit [serves TLS](../configuration/#settings), with a user's name and password.

The examples below leave out `-u "admin:$EDGEWIT_PASSWORD"` to stay short; add it while security is on.

## Things to set

- **A user of its own.** Give each tool a user with only the access it needs, or an
  [API key](../users-and-roles/#api-keys). The built-in role `logstash` suits a log shipper, `readall` a dashboard.
- **The first write creates the index,** from its index template when one matches. To have a mistyped name refused instead, say which names a write may create; the first
  pattern that matches decides, and `false` allows none:

  ```bash
  curl -X PUT "http://<host>:9200/_cluster/settings" -H 'Content-Type: application/json' \
    -d '{"persistent": {"action.auto_create_index": "+logs-*,-*"}}'
  ```

  A refused write is a `404` `index_not_found_exception` that names the pattern.
- **Fields nobody mapped** get a type from their first value. Give the index or its template `"dynamic": false` to keep
  them in `_source` without indexing them, or `"strict"` to refuse them. See [Mappings](../mappings/).
- **Templates of both kinds work:** composable ones (`_index_template`) and, since 10.0.0, the
  [legacy `_template`](#legacy-templates) of older shippers. Storage settings that change nothing in
  Edgewit, such as `index.codec`, are accepted.
- **Index lifecycle** is ISM (`_plugins/_ism`), as in OpenSearch, not Elasticsearch's ILM. Turn ILM off in the shipper.
- **Keep an index out of wildcards.** With `"index.hidden": true`, `logs-*` and `_all` skip the index. Its
  name and its aliases still reach it, and so does a request with `expand_wildcards=all`.

  ```bash
  curl -X PUT "http://<host>:9200/logs-archive/_settings" \
    -H 'Content-Type: application/json' -d '{"index.hidden": true}'
  curl "http://<host>:9200/logs-*/_search"                        # skips logs-archive
  curl "http://<host>:9200/logs-*/_search?expand_wildcards=all"   # searches it too
  ```
- **Keep an alias out of wildcards** (23.10.0) with `"is_hidden": true`. Its full name still reaches its indices, and `GET /_alias` shows it. An alias
  is hidden on all its indices or on none:

  ```bash
  curl -X POST "http://<host>:9200/_aliases" -H 'Content-Type: application/json' -d '{
    "actions": [{ "add": { "index": "logs-2026", "alias": "logs-internal", "is_hidden": true } }]
  }'
  ```
- **Leave indices out of a wildcard** (23.9.0). After a wildcard, `-` takes a name or another wildcard out:

  ```bash
  curl "http://<host>:9200/logs-*,-logs-test*/_search"          # every logs-* index but the test ones
  curl -X DELETE "http://<host>:9200/logs-*,-logs-2026-*"       # keeps those of 2026
  ```

  Earlier versions refused an excluded name with a 404, but passed over an excluded wildcard: that `DELETE` deleted the
  indices of 2026 too.
- **Say which indices a wildcard reaches** (12.0.0). `expand_wildcards` takes `open`, `closed`, `hidden`, `all` and `none`, and
  works on changes too:

  ```bash
  curl "http://<host>:9200/logs-*/_mapping?expand_wildcards=open,closed"       # closed indices too
  curl -X DELETE "http://<host>:9200/logs-2025-*?expand_wildcards=closed"      # only the closed ones
  curl "http://<host>:9200/logs-a,logs-b/_search?ignore_unavailable=true"      # leaves out a missing or closed one
  curl "http://<host>:9200/logs-*/_count?allow_no_indices=false"               # a 404 when nothing matches
  ```
- **Change a document only if nobody else did.** Read it, then send its `_seq_no` and `_primary_term` back with the
  write. When someone changed it in between, the answer is a `409` and nothing is written: read it again.

  ```bash
  curl "http://<host>:9200/stock/_doc/1"   # "_seq_no": 7, "_primary_term": 1
  curl -X PUT "http://<host>:9200/stock/_doc/1?if_seq_no=7&if_primary_term=1" \
    -H 'Content-Type: application/json' -d '{"left": 4}'
  ```

## Typed keys

Java and .NET clients ask for `typed_keys` to learn what each aggregation is. Since 13.2.0 its type stands in front of its
name:

```bash
curl "http://<host>:9200/logs/_search?size=0&typed_keys&filter_path=aggregations" -H 'Content-Type: application/json' -d '{
  "aggs": {"services": {"terms": {"field": "service"}}, "slowest": {"max": {"field": "ms"}}}
}'
```

```json
{"aggregations": {"max#slowest": {"value": 812.0}, "sterms#services": {"buckets": [{"key": "checkout", "doc_count": 3}], "...": "..."}}}
```

`terms` on text is `sterms`, on whole numbers and dates `lterms`, on fractions `dterms`. Suggestions have a type too:
`term#`, `phrase#` or `completion#`. The same clients send `request_cache`, `batched_reduce_size` and
`max_concurrent_shard_requests`. Edgewit accepts them, and they change nothing.

## Clients that send no body with a `GET`

Some HTTP libraries drop the body of a `GET`. Send the same request as a `POST`, or put the body in the URL (19.1.0):

```sh
curl -G 'http://<host>:9200/logs/_search' \
  --data-urlencode 'source={"query": {"match": {"message": "timeout"}}}' \
  --data-urlencode 'source_content_type=application/json'
```

## Errors with their causes in one line

With `error_trace=true` every error has a `stack_trace` (19.1.0). Where OpenSearch prints its Java stack, Edgewit gives the first line of it: the index, the class and the reason of the error, and those of its causes.

## Misspelled names

A name that is wrong comes back with the names near it (19.5.0), as in OpenSearch. This holds for queries, aggregations
and their parameters, for parameters in the URL and for the settings of an index.

| Sent | Answer |
|---|---|
| `{"query": {"mtach": {}}}` | `unknown query [mtach] did you mean [match]?` |
| `{"aggs": {"a": {"avg": {"feild": "n"}}}}` | `[avg] unknown field [feild] did you mean [field]?` |
| `GET /logs/_search?ignore_unavailble=true` | `unrecognized parameter: [ignore_unavailble] -> did you mean [ignore_unavailable]?` |
| `{"settings": {"number_of_shard": 1}}` | `unknown setting [index.number_of_shard] did you mean [index.number_of_shards]?` |

## Legacy templates

Older shippers write `PUT /_template/{name}`, the kind of template that came before `_index_template`. Since 10.0.0 these
work as in OpenSearch:

```bash
curl -X PUT "http://<host>:9200/_template/logs" -H 'Content-Type: application/json' -d '{
  "index_patterns": ["logs-*"],
  "order": 1,
  "settings": {"number_of_shards": 1},
  "mappings": {"properties": {"service": {"type": "keyword"}}}
}'
```

- **All that match apply together.** Where two say something else about the same setting or field, the higher `order` wins,
  and the body that creates the index wins over both.
- **A composable template takes their place.** If one matches the new index, no legacy template is read.
- **In a cluster,** upgrade every node before you store one.

## Tested with

| Tool | Notes | Example |
|---|---|---|
| `curl` | Works | [Quick start](../../getting-started/quick-start/) |
| `opensearch-py` 3.2 | Works unchanged; in CI | [Search from Python](../../blog/example-python-client/) |
| `@opensearch-project/opensearch` 3.10 (JavaScript) | Works unchanged; in CI | |
| Fluent Bit 4.1 (`opensearch` output) | Works, with `Suppress_Type_Name On`; in CI | |
| Vector 0.64 (`elasticsearch` sink) | Works | [Ship logs with Vector](../../blog/example-vector-logs/) |
| Grafana 13.4 with the OpenSearch data source 2.34 | Dashboards, Explore and alerting with Lucene queries; in CI | [Grafana](#grafana) |
| OpenSearch Dashboards 3.10 | Discover, visualizations, TSVB, Timeline, dashboards and saved objects; in CI, without Dashboards' security plugin | [OpenSearch Dashboards](#opensearch-dashboards) |

Edgewit refuses query parameters it does not implement, so a tool that always sends an extra parameter fails until
Edgewit accepts it. Other tools (Logstash, Data Prepper) should work for the APIs above but are not tested yet. If you try one, please
[tell us how it went](https://github.com/viljami/edgewit/discussions).

## OpenSearch Dashboards

[OpenSearch Dashboards](https://docs.opensearch.org/3.10/dashboards/) 3.10 runs on Edgewit. To have users sign in, set it up with
[OpenID Connect](../single-sign-on/#sign-in-to-opensearch-dashboards) or [SAML](../single-sign-on/#saml). This is the setup CI tests:
Dashboards without its security plugin, on an Edgewit started with `DISABLE_SECURITY_PLUGIN=true` on a network nothing
else reaches:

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

Edgewit answers `_plugins/_sql` and `_plugins/_ppl`, in a cluster too (14.8.0), but **Query Workbench** is not tested.
[Alerting](../alerting/) and [notifications](../notifications/) (10.0.0), [anomaly detection](../anomaly-detection/) (23.0.0), index
management, [snapshots](../backups/), [search experiments](../search-experiments/) (23.3.0) and [saved notebooks and panels](../notebooks-and-panels/) (25.4.0) have the APIs of OpenSearch's plugins;
their pages in Dashboards are not tested. [Workload management](../sharing-a-node/) has its API too (25.8.0). Security analytics needs a plugin that Edgewit does not have.

A test in Edgewit's CI starts this Dashboards in Docker, waits until it is green, saves and loads index patterns,
visualizations and a dashboard, and runs Discover's search, a visualization's aggregation and a Timeline expression
through it.

## Grafana

Install the [OpenSearch data source](https://grafana.com/grafana/plugins/grafana-opensearch-datasource/) and add a
data source with these settings:

- **URL:** `http://<host>:9200`.
- **Basic auth:** on, with a user of Edgewit that may read the indices, such as one with the role `readall_and_monitor`.
- **Index name:** an index, an alias or a pattern such as `logs-*`; **Time field name:** your date field, such as
  `@timestamp`.
- **Version:** leave it to **Get Version and Save**: Edgewit reports OpenSearch 3.10.1, and the data source builds
  its queries for that.
- **Logs:** set the message and level fields if you use Explore's logs view.

**Save & test** should answer "Index OK. Time field name OK." Lucene queries work in dashboards, Explore and alert
rules, with every metric and bucket type the data source offers. CI runs all of them through Grafana but `geohash_grid` and `nested`,
which Edgewit answers since 13.0.0 and 5.0.0. Use Lucene queries: CI does not test the data source's **PPL** mode either. Scripts in **Moving Function** and
**Bucket Script** may use arithmetic on their variables and `MovingFunctions`, which covers the data source's own
defaults.

A test in Edgewit's CI starts this Grafana and plugin in Docker and runs each query type, a logs query and an alert
rule through it, so a change that breaks Grafana fails the build.
