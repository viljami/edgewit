---
title: Prometheus in PPL
description: Name a Prometheus server as a data source, and ask for its metrics in PPL, next to your documents. Or send PromQL through Edgewit, and read its rules, alerts and silences.
---

Log lines are in Edgewit, measurements are in Prometheus, and the question is about both. With a data source (39.0.0), a PPL query reads a metric as if it were an index. The measurements stay where they are.

To copy metrics into Edgewit instead, see [Metrics from devices](../metrics/#from-a-prometheus).

## Name the server

```sh
curl -u "admin:$EDGEWIT_PASSWORD" localhost:9200/_plugins/_query/_datasources \
  -H 'Content-Type: application/json' -d '{
  "name": "prom",
  "connector": "prometheus",
  "properties": {"prometheus.uri": "http://prometheus:9090"},
  "allowedRoles": ["operators"]
}'
```

`GET`, `PUT`, `PATCH` and `DELETE` on the same address show, replace, change and remove it. `"status": "disabled"` turns it off for a while.

| Property | What it is |
|---|---|
| `prometheus.uri` | Where the server is: `http` or `https` |
| `prometheus.auth.type` | `basicauth` with `prometheus.auth.username` and `.password`, or `awssigv4` with `prometheus.auth.region`, `.access_key` and `.secret_key` for Amazon's service |
| `prometheus.ruler.uri` | Where rules are, if elsewhere, as with Cortex or Mimir |
| `alertmanager.uri` | The Alertmanager, with `alertmanager.auth.*` like those above. Without it, Edgewit asks under `/alertmanager` of `prometheus.uri` |

Credentials are never shown again. They are in `_ql/datasources.json` in the data directory, which only Edgewit's user can read.

**Who may ask:** users with one of the `allowedRoles`, and administrators. Without `allowedRoles`, administrators only. Nobody needs a permission on an index for a metric.

## Read a metric

`source=prom.` and its name. Each measurement is a row, and each label a column:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" localhost:9200/_plugins/_ppl \
  -H 'Content-Type: application/json' -d '{
  "query": "source=prom.pump_pressure | where @timestamp > \"2024-01-01 00:00:00\" and @timestamp < \"2024-01-01 01:00:00\""
}'
```

| `instance` | `@timestamp` | `@value` | `job` |
|---|---|---|---|
| a:1 | 2024-01-01 00:00:00 | 1.0 | north |
| a:1 | 2024-01-01 00:00:15.5 | 2.5 | north |
| b:1 | 2024-01-01 00:00:00 | 7.0 | south |

Without a time you get the last hour. Times are in UTC. Prometheus gives about 250 values of each series for the time that you ask for, as for a chart: a day has one in six minutes. To look at every value, use `stats`.

An average for each minute and pump is computed in Prometheus:

```text
source=prom.pump_pressure | stats avg(@value) by span(@timestamp, 1m), job
```

The time of a row is the end of its minute. `_plugins/_ppl/_explain` shows the PromQL that is sent:

```text
avg by(job) (avg_over_time(pump_pressure{}[1m]))
```

What Prometheus computes:

- **the time**, as `@timestamp` with `>`, `>=`, `<` or `<=`, to the second,
- **labels that equal a text**, such as `job = "north"`,
- **one `stats` right after that**: `avg`, `sum`, `min`, `max` or `count` of `@value`, with a `span` of `@timestamp`, or the same as a [`timechart`](../ppl/#chart-groups-over-time).

Other conditions, such as `@value > 2`, `job != "north"` or `like(job, "n%")`, and all further commands work on the rows that come back. Before a `stats` they are refused, because it would count the wrong rows: put the `stats` of Prometheus first, and a `where` after it.

## Put measurements next to documents

The index `alarms` has the site of each alarm and when it came. How far did the pressure fall in the half hour after it?

```text
source=alarms
| join left=a right=p
    on a.site = p.site
    and p.`@timestamp` >= a.at
    and p.`@timestamp` < date_add(a.at, interval 30 minute) [
      source=prom.pump_pressure_bar
      | where @timestamp >= "2026-12-30 14:00:00" and @timestamp < "2026-12-30 16:00:00"
    ]
| stats min(@value) as lowest, max(@value) as highest by at, site, text
```

| `lowest` | `highest` | `at` | `site` | `text` |
|---|---|---|---|---|
| 1.02 | 4.3 | 2026-12-30 14:20:00 | north | valve 4 does not close |
| 1.01 | 2.74 | 2026-12-30 14:31:00 | north | low pressure |

A metric can be wherever a PPL query reads an index: first, in a [`join`](../ppl/#join-two-indices), or [in brackets in a condition](../ppl/#ask-another-index-in-a-condition). In a list, as in `source=alarms, prom.up`, it is taken for an index.

## See what there is

| Query | What it shows |
|---|---|
| `show datasources` | The data sources |
| `source=prom.information_schema.tables` | The metrics of one, with type, unit and description |
| `describe prom.pump_pressure` | The columns of a metric |

## Ask in PromQL

Inside PPL, `query_range` gives a row for each series, with its times and values as lists:

```text
source=prom.query_range("sum by(job) (rate(pump_starts_total[5m]))", 1704067200, 1704070800, "60s")
```

`query_exemplars(query="…", starttime=…, endtime=…)` gives the traces behind a histogram.

Without PPL, `_directquery` hands on the query and the answer:

```sh
curl -u "admin:$EDGEWIT_PASSWORD" localhost:9200/_plugins/_directquery/_query/prom \
  -H 'Content-Type: application/json' -d '{
  "query": "pump_pressure > 2",
  "language": "promql",
  "options": {"queryType": "instant", "time": "1704067200"}
}'
```

With `"queryType": "range"`, give `start`, `end` and `step`.

## Rules, alerts and silences

Under `/_plugins/_directquery/_resources/prom/`:

| Request | What it does |
|---|---|
| `GET api/v1/labels`, `…/label/job/values`, `…/series?match[]=up`, `…/metadata` | What the server knows |
| `GET api/v1/alerts`, `GET api/v1/rules[/{namespace}]` | Alerts and rules |
| `POST`, `DELETE api/v1/rules/{namespace}`, `DELETE …/{group}` | Writes and removes rules in YAML, where the server has an API for it: Cortex, Mimir and Amazon's do |
| `GET alertmanager/api/v2/alerts`, `…/alerts/groups`, `…/silences`, `…/receivers`, `…/status` | What the Alertmanager knows |
| `POST alertmanager/api/v2/silences`, `DELETE alertmanager/api/v2/silence/{id}` | Starts and ends a silence |

Roles need `cluster:admin/opensearch/direct_query/read/query`, `…/read/resources` and `…/write/resources` for these, next to being one of the `allowedRoles`.

## Limits and defaults

| Cluster setting | Default | |
|---|---|---|
| `plugins.query.datasources.enabled` | `true` | Turns all data sources off |
| `plugins.query.datasources.limit` | 20 | How many there can be |
| `plugins.query.datasources.uri.hosts.denylist` | none | Addresses and networks that are never asked, such as `10.0.0.0/8` |

- An answer of a server can have 32 MB, and has to come within 60 seconds. Redirects are not followed.
- Link-local addresses such as `169.254.169.254`, where clouds keep credentials, are never asked.
- For a server with a certificate of your own authority, name the PEM file in [`datasources.ca_file`](../configuration/).
- OpenSearch's sources `s3glue` and `security_lake`, which need Spark in AWS, are refused. SQL reads no metrics, only PPL does.
