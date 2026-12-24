---
title: Alerting
description: Let Edgewit search on a schedule and tell you when something is wrong, with the API of OpenSearch's alerting plugin.
---

A monitor (10.0.0) searches on a schedule. Its triggers look at the result, and when one fires, Edgewit opens an alert and
sends a message to a [notification channel](../notifications/). The API is that of OpenSearch's alerting plugin, so most
monitors you have can be copied.

## Make a monitor

First make a channel; here it is called `ops-slack`, as in the [notifications guide](../notifications/). Then a monitor that
looks at the last five minutes of logs, once a minute:

```sh
curl -X POST localhost:9200/_plugins/_alerting/monitors -H 'Content-Type: application/json' -d '{
  "name": "Too many errors",
  "monitor_type": "query_level_monitor",
  "enabled": true,
  "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
  "inputs": [{"search": {
    "indices": ["logs-*"],
    "query": {"size": 0, "query": {"bool": {"filter": [
      {"term": {"level": "error"}},
      {"range": {"@timestamp": {"gte": "{{period_end}}||-5m", "lte": "{{period_end}}", "format": "epoch_millis"}}}
    ]}}}
  }}],
  "triggers": [{"query_level_trigger": {
    "name": "more than ten",
    "severity": "1",
    "condition": {"script": {"source": "ctx.results[0].hits.total.value > 10", "lang": "painless"}},
    "actions": [{
      "name": "tell",
      "destination_id": "ops-slack",
      "subject_template": {"source": "Errors"},
      "message_template": {"source": "{{ctx.monitor.name}}: {{ctx.results.0.hits.total.value}} errors in five minutes"},
      "throttle_enabled": true,
      "throttle": {"value": 30, "unit": "MINUTES"}
    }]
  }}]
}'
```

Try it before you rely on it. This runs the monitor now and shows what it found and what it would send, without sending it:

```sh
curl -X POST 'localhost:9200/_plugins/_alerting/monitors/<id>/_execute?dryrun=true'
```

Without `dryrun`, messages are sent and alerts are opened.

## The three kinds

| `monitor_type` | Looks at | Trigger |
|---|---|---|
| `query_level_monitor` | The result of a search | `query_level_trigger`: one alert |
| `bucket_level_monitor` | The buckets of an aggregation, all pages of a `composite` too | `bucket_level_trigger`: one alert for each bucket, such as each host |
| `cluster_metrics_monitor` | `_cluster/health`, `_cluster/stats`, `_cluster/settings` or `_nodes/stats` | `query_level_trigger` |

A `schedule` is a `period` or a `cron` expression with a `timezone`:
`{"cron": {"expression": "0 9 * * 1-5", "timezone": "Europe/Helsinki"}}`.

## One alert for each host

```json
{
  "name": "Hot hosts",
  "monitor_type": "bucket_level_monitor",
  "enabled": true,
  "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
  "inputs": [{"search": {"indices": ["metrics-*"], "query": {
    "size": 0,
    "query": {"range": {"@timestamp": {"gte": "{{period_end}}||-5m", "lte": "{{period_end}}", "format": "epoch_millis"}}},
    "aggs": {"hosts": {
      "composite": {"sources": [{"host": {"terms": {"field": "host"}}}]},
      "aggs": {"temp": {"avg": {"field": "temperature"}}}
    }}
  }}}],
  "triggers": [{"bucket_level_trigger": {
    "name": "over 80 degrees",
    "severity": "2",
    "condition": {
      "buckets_path": {"temp": "temp"},
      "parent_bucket_path": "hosts",
      "script": {"source": "params.temp > 80"}
    },
    "actions": [{
      "name": "tell",
      "destination_id": "ops-slack",
      "message_template": {"source": "Too hot: {{#ctx.newAlerts}}{{bucket_keys}} {{/ctx.newAlerts}}"},
      "action_execution_policy": {"action_execution_scope": {"per_execution": {}}}
    }]
  }}]
}
```

With `per_execution`, one message names all new hosts. Leave `action_execution_policy` out to get a message for each host. When more
than 50 hosts have alerts, you get one message about all of them anyway, as in OpenSearch.

## Conditions and messages

A condition is a short script over `ctx`. Edgewit runs comparisons, arithmetic, `&&`, `||`, `!`, `? :`, `if`, variables,
`Math`, `size()`, `length`, `contains` and checks for `null`. A script that needs more is refused when you save the
monitor, not when it should have warned you.

| In `ctx` | What it is |
|---|---|
| `ctx.results[0]` | The answer to the search |
| `ctx.monitor`, `ctx.trigger` | Their `name`, and the trigger's `severity` |
| `ctx.periodStart`, `ctx.periodEnd` | The time of this run |
| `ctx.error` | Why the search failed |
| `ctx.newAlerts`, `ctx.dedupedAlerts`, `ctx.completedAlerts` | The buckets, in messages of a bucket-level trigger |

Messages are mustache templates over the same names, with everything that
[search templates](../search-templates/#what-a-template-can-hold) have.

A search that fails leaves `ctx.results` empty, and a message that reads `ctx.results.0` is then not sent. Loop over the
results to get it anyway: `{{#ctx.results}}{{hits.total.value}} errors{{/ctx.results}} {{ctx.error}}`.

## See and acknowledge alerts

```sh
curl 'localhost:9200/_plugins/_alerting/monitors/alerts?alertState=ACTIVE'

curl -X POST localhost:9200/_plugins/_alerting/monitors/<id>/_acknowledge/alerts \
  -H 'Content-Type: application/json' -d '{"alerts": ["<alert id>"]}'
```

| State | Meaning |
|---|---|
| `ACTIVE` | The trigger fires |
| `ACKNOWLEDGED` | Somebody takes care of it: no more messages until it is over |
| `COMPLETED` | The trigger no longer fires |
| `ERROR` | The search or the condition failed; `error_message` says why |
| `DELETED` | The monitor or its trigger is gone |

Alerts that are over are kept for 60 days.

## Who may do what

| Permission | Lets a user |
|---|---|
| `cluster:admin/opendistro/alerting/monitor/write` | Make and change monitors |
| `cluster:admin/opendistro/alerting/monitor/{get,search,delete}` | See, find and remove monitors |
| `cluster:admin/opendistro/alerting/monitor/execute` | Run one now |
| `cluster:admin/opendistro/alerting/alerts/{get,ack}` | See and acknowledge alerts |

A monitor searches as the user who last wrote it, with the roles that user has at that moment, and they must be allowed to
search its indices. Fields and documents hidden from the user are hidden from the monitor. If you turn security on after
you made monitors, write them again.

:::caution
Whoever may see alerts sees what is in their buckets, and whoever reads the channel sees the messages, whatever roles they
have. Do not put more into them than those people may know.
:::

## In a cluster

The cluster manager runs the monitors, and the next manager goes on with them. `GET /_plugins/_alerting/stats` says which
node it is and when each monitor last ran.

## Limits

- Document-level, PPL and composite monitors, comments and destinations are not supported; they are refused.
- There can be 1000 monitors with 10 triggers each. Four run at once, and a search has 30 seconds.
- A monitor has at most 10,000 alerts. A run that would make more fails.
- A message has at most 1 MiB, and all messages of a run 16 MiB. One that is longer is not sent, and `_execute` shows why.
- All monitors together have at most 10 MiB.
- Runs that were missed while Edgewit was off are not made up for.
- An alert cannot tell you that Edgewit itself is down. Watch it from another machine too.
