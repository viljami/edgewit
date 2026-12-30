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

## The four kinds

| `monitor_type` | Looks at | Trigger |
|---|---|---|
| `query_level_monitor` | The result of a search | `query_level_trigger`: one alert |
| `bucket_level_monitor` | The buckets of an aggregation, all pages of a `composite` too | `bucket_level_trigger`: one alert for each bucket, such as each host |
| `cluster_metrics_monitor` | [The state of clusters](#watch-the-cluster-and-others) | `query_level_trigger` |
| `doc_level_monitor` (23.5.0) | Each document written since the last run | `document_level_trigger`: one alert for each document |

A `schedule` is a `period` or a `cron` expression with a `timezone`:
`{"cron": {"expression": "0 9 * * 1-5", "timezone": "Europe/Helsinki"}}`.

## Watch the cluster, and others

A `cluster_metrics_monitor` asks an API about the cluster instead of searching. This one tells when an index is red:

```json
{
  "name": "Red indices",
  "monitor_type": "cluster_metrics_monitor",
  "enabled": true,
  "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
  "inputs": [{"uri": {"path": "_cat/indices"}}],
  "triggers": [{"query_level_trigger": {
    "name": "any is red",
    "severity": "1",
    "condition": {"script": {
      "source": "for (row in ctx.results[0].indices) { if (row.health == 'red') { return true } } return false",
      "lang": "painless"
    }},
    "actions": [{
      "name": "tell",
      "destination_id": "ops-slack",
      "message_template": {"source": "Red:{{#ctx.results.0.indices}} {{index}} {{health}}{{/ctx.results.0.indices}}"}
    }]
  }}]
}
```

| `path` | `path_params` | In `ctx.results[0]` |
|---|---|---|
| `_cluster/health` | indices | `status`, `number_of_nodes`, … |
| `_cluster/stats` | nodes | `indices`, `nodes`, … |
| `_cluster/settings` | | `persistent`, `transient` |
| `_nodes/stats` | | `nodes`, by id |
| `_cat/indices` (31.0.0) | indices | `indices`: rows |
| `_cat/shards` (31.0.0) | indices | `shards`: rows, with `primaryOrReplica` |
| `_cat/recovery` (31.0.0) | indices | each index, with its `shards` |
| `_cat/snapshots` (31.0.0) | a repository, needed | `snapshots` |
| `_cat/tasks` (31.0.0) | | `tasks` |
| `_cat/pending_tasks` (31.0.0) | | `tasks` |

`"path": "_cluster/health", "path_params": "logs"` asks about one index. The same as a `url` is `http://localhost:9200/_cluster/health/logs`, on
whatever port Edgewit listens: OpenSearch takes no other.

To watch several clusters from one, name them ([remote clusters](../remote-clusters/) in the settings of this one, and its own name):

```json
"inputs": [{"uri": {"path": "_cluster/health", "clusters": ["west", "east", "edgewit"]}}]
```

- The condition is asked about each cluster alone, with its answer below its name:
  `for (cluster in ctx.results[0].values()) { if (cluster.status == 'red') { return true } }`.
- There is one alert, and its `clusters` are those that the condition holds for.
- Each cluster answers with the permissions that its own roles give the user who wrote the monitor.
- A cluster that does not answer opens an alert in the state `ERROR`, which names it.

`GET _plugins/_alerting/remote/indexes?indexes=west:logs-*` lists indices of other clusters with their health; add `include_mappings=true` for their fields.
To turn all of this off, set `plugins.alerting.cross_cluster_monitoring_enabled` to `false`.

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

## One alert for each document

Some events matter one by one: a sign-in to the root account, a changed firewall rule. A document-level monitor holds every new
document against a list of queries, in the syntax of
[`query_string`](https://docs.opensearch.org/latest/query-dsl/full-text/query-string/). Its triggers name the queries:

```json
{
  "name": "Sign-ins",
  "monitor_type": "doc_level_monitor",
  "enabled": true,
  "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
  "inputs": [{"doc_level_input": {
    "indices": ["auth-logs"],
    "queries": [
      {"id": "1", "name": "root", "query": "user:root", "tags": ["risky"]},
      {"id": "2", "name": "abroad", "query": "NOT country:FI", "tags": ["risky"]},
      {"id": "3", "name": "failed", "query": "outcome:failure"}
    ]
  }}],
  "triggers": [{"document_level_trigger": {
    "name": "risky and it worked",
    "severity": "1",
    "condition": {"script": {"source": "query[tag=risky] && !query[name=failed]", "lang": "painless"}},
    "actions": [{
      "name": "tell",
      "destination_id": "ops-slack",
      "message_template": {"source": "{{#ctx.alerts}}{{#sample_documents}}{{_source.user}} from {{_source.country}}{{/sample_documents}}{{/ctx.alerts}}"}
    }]
  }}]
}
```

- A condition joins `query[name=…]`, `query[id=…]` and `query[tag=…]` with `&&`, `||`, `!` and parentheses. `return true` picks every
  document that matches any query.
- The monitor starts with what is written after you save it. Each run goes on where the last one ended, also after a restart or a failed
  search. `_execute?dryrun=true` tries it on all documents.
- Name indices, aliases or data streams in full. Patterns such as `logs-*` are refused, as in OpenSearch.
- A document-level alert stays `ACTIVE` until you acknowledge it. It then moves to the history.

Every match is also kept as a *finding* for 60 days, even when the monitor has no trigger:

```sh
curl 'localhost:9200/_plugins/_alerting/findings/_search?searchString=risky'
```

A finding names the queries that matched, and shows the document to those who may read its index.

## One alert when several monitors agree

Failed sign-ins happen every day, and so do new administrators. Both in the same minute should wake somebody. A *workflow*, which
Dashboards calls a composite monitor, runs monitors that you already have and looks at which of them found something:

```sh
curl -X POST localhost:9200/_plugins/_alerting/workflows -H 'Content-Type: application/json' -d '{
  "name": "Break-in",
  "enabled": true,
  "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
  "inputs": [{"composite_input": {"sequence": {"delegates": [
    {"order": 1, "monitor_id": "<failed sign-ins>"},
    {"order": 2, "monitor_id": "<new administrators>"}
  ]}}}],
  "triggers": [{"chained_alert_trigger": {
    "name": "both at once",
    "severity": "1",
    "condition": {"script": {
      "source": "monitor[id=<failed sign-ins>] && monitor[id=<new administrators>]", "lang": "painless"
    }},
    "actions": [{
      "name": "wake somebody",
      "destination_id": "ops-slack",
      "message_template": {"source": "{{ctx.monitor.name}}: {{ctx.alertGeneratingMonitors}}"}
    }]
  }}]
}'
```

- **Set the monitors to `"enabled": false`** if they should only run in the workflow. One that is on also runs by itself, and tells by itself.
- **The monitors send nothing** as a part of the workflow. What each found is kept in the history as an alert in the state `AUDIT`.
- **See the alerts** with `GET /_plugins/_alerting/workflows/alerts?workflowIds=<id>&getAssociatedAlerts=true`, and acknowledge them with
  `POST /_plugins/_alerting/workflows/<id>/_acknowledge/alerts`.
- **Narrow the search step by step:** with `"chained_monitor_findings": {"monitor_id": "<first>"}`, a delegate looks only at the documents that
  an earlier document-level monitor found.
- A monitor that a workflow runs cannot be deleted. `DELETE …/workflows/<id>?deleteDelegateMonitors=true` removes both.

## Ask with PPL

Which hosts had more than ten errors? In [PPL](../sql/) that is one line, and a monitor can ask it (30.2.0):

```sh
curl -X POST localhost:9200/_plugins/_alerting/monitors -H 'Content-Type: application/json' -d '{
  "name": "Hosts with errors",
  "monitor_type": "ppl_monitor",
  "enabled": true,
  "schedule": {"period": {"interval": 5, "unit": "MINUTES"}},
  "inputs": [{"ppl_input": {
    "query": "source=logs-app | where `@timestamp` > date_sub(now(), interval 5 minute) | where level = \"error\" | stats count() as errors by host",
    "query_language": "ppl"
  }}],
  "triggers": [{"ppl_trigger": {
    "name": "more than ten",
    "severity": "1",
    "type": "custom",
    "custom_condition": "where errors > 10",
    "actions": [{
      "name": "tell",
      "destination_id": "ops-slack",
      "message_template": {"source": "{{#ctx.ppl_query_results}}{{host}}: {{errors}} errors. {{/ctx.ppl_query_results}}"}
    }]
  }}]
}'
```

- **`custom`** adds its `where` to the query and fires when a row is left. Its message sees those rows.
- **`number_of_results`** counts the rows of the query: `"num_results_condition": ">", "num_results_value": 3`. It also takes `>=`, `<`, `<=`, `==`
  and `!=`.
- The query says which time it looks at; the schedule does not add one.
- A monitor whose index or field is not there is refused when you save it.
- The alert keeps the `query` and its rows as `query_results`. Past 3000 characters of rows, alerts and messages say that they were too large: let the query
  count or `fields` leave out what nobody reads.
- A workflow cannot run such a monitor, and every node of a cluster has to run 30.2.0 or later.

## Conditions and messages

A condition is a [Painless script](../scripts/) that returns `true` or `false`, with functions, loops, lists and `params` (37.0.0). This one warns
when more than two hosts have errors above a limit that you can change without touching the script:

```json
"condition": {"script": {
  "source": "int over = 0; for (h in ctx.results[0].aggregations.hosts.buckets) { if (h.doc_count > params.limit) { over++; } } return over > 2;",
  "params": {"limit": 100}
}}
```

Try a condition before you rely on it: `POST _plugins/_alerting/monitors/_execute?dryrun=true` with the monitor as its body runs it once and sends nothing. The
answer has `triggered`, and `error` when the script is wrong. A monitor with a wrong script can be saved, as in OpenSearch, and then makes an alert in the state
`ERROR` at each run.

A bucket-level trigger asks its script about each bucket. The script reads the values that `buckets_path` names as `params.temp`, and may have
`params` of its own. `composite_agg_filter`, or `filter` when the parent is a `terms` aggregation, leaves out buckets by their keys before the script sees them.
A stored script works there too: `"script": {"id": "too-hot"}`.

| In `ctx` | What it is |
|---|---|
| `ctx.results[0]` | The answer to the search, or of the [cluster](#watch-the-cluster-and-others) |
| `ctx.monitor`, `ctx.trigger` | Their `id` and `name`, the monitor's `version` and `enabled`, and the trigger's `severity` |
| `ctx.periodStart`, `ctx.periodEnd` | The time of this run |
| `ctx.error` | Why the search failed |
| `ctx.alert` | In a condition: the alert that is open, as `ctx.alert.alert`, with its `id`, `version` and `acknowledged`; `null` when there is none |
| `ctx.newAlerts`, `ctx.dedupedAlerts`, `ctx.completedAlerts` | The buckets, in messages of a bucket-level trigger |
| `ctx.ppl_query_results` | The rows, in messages of a monitor that asks with PPL |
| `ctx.alerts` | In messages of a document-level trigger: each with `related_doc_ids`, `finding_ids`, `associated_queries` and `sample_documents` |

Messages are mustache templates over the same names, with everything that
[search templates](../search-templates/#what-a-template-can-hold) have. The `params` of a `message_template` are names at its top: `{{team}}`.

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
| `AUDIT` | A monitor found it as a part of a workflow |

Alerts that are over are kept for 60 days.

## Write down what you tried

Who takes over at eight should not start from nothing. A comment on an alert says what was tried:

```sh
curl -X POST localhost:9200/_plugins/_alerting/comments/<alert id> \
  -H 'Content-Type: application/json' -d '{"content": "Restarted the proxy. Errors go down, watch it until nine."}'

curl localhost:9200/_plugins/_alerting/comments/_search \
  -H 'Content-Type: application/json' -d '{"query": {"term": {"entity_id": "<alert id>"}}}'
```

- `PUT` and `DELETE /_plugins/_alerting/comments/<comment id>` change and remove one. With security on, only its author and users with the
  role `all_access` may.
- Messages of query- and bucket-level triggers can show the three newest:
  `{{#ctx.alert.comments}}{{user}}: {{content}} {{/ctx.alert.comments}}`.
- An alert takes 500 comments of 2000 characters. They are kept for 60 days, also after the alert is over; the settings are [below](#limits).

| Setting | Default |
|---|---|
| `plugins.alerting.comments_enabled` | `true` |
| `plugins.alerting.max_comment_character_length` | `2000` |
| `plugins.alerting.max_comments_per_alert` | `500` |
| `plugins.alerting.max_comments_per_notification` | `3` |

## How long alerts are kept

Alerts that are over, findings and comments each go to a hidden index behind an alias. When it is full or old, a new one takes its place (30.3.0), and it is
deleted 60 days later:

| | Alerts that are over | Findings | Comments |
|---|---|---|---|
| The alias, `…-write` | `.opendistro-alerting-alert-history` | `.opensearch-alerting-finding-history` | `.opensearch-alerting-comments-history` |
| Full at 1,000 documents | `alert_history_max_docs` | `alert_finding_max_docs` | `comments_history_max_docs` |
| Old at 30 days | `alert_history_max_age` | `finding_history_max_age` | `comments_history_max_age` |
| Looked at every 12 hours | `alert_history_rollover_period` | `alert_finding_rollover_period` | `comments_history_rollover_period` |
| Kept for 60 days more | `alert_history_retention_period` | `finding_history_retention_period` | `comments_history_retention_period` |

All names start with `plugins.alerting.`. This starts a new index of findings at 100,000 documents, for a monitor that finds thousands a day:

```sh
curl -X PUT localhost:9200/_cluster/settings -H 'Content-Type: application/json' -d '{
  "persistent": {"plugins.alerting.alert_finding_max_docs": 100000}
}'
```

There is at most one new index a day. `plugins.alerting.alert_history_enabled: false` deletes an alert when it is over;
`plugins.alerting.alert_finding_enabled: false` keeps findings in one index.

## Limits

`PUT /_cluster/settings` changes these while Edgewit runs (28.2.0). This lets an action wait for a week between two messages, and keeps alerts for ten days:

```sh
curl -X PUT localhost:9200/_cluster/settings -H 'Content-Type: application/json' -d '{
  "persistent": {
    "plugins.alerting.action_throttle_max_value": "7d",
    "plugins.alerting.alert_history_retention_period": "10d"
  }
}'
```

| Setting | Default | What it does |
|---|---|---|
| `plugins.alerting.monitor.max_monitors` | `1000` | How many monitors there may be |
| `plugins.alerting.monitor.max_triggers` | `10` | How many triggers a monitor or a workflow may have, at most 50 |
| `plugins.alerting.action_throttle_max_value` | `24h` | The longest `throttle` of a monitor's action |
| `plugins.alerting.max_actionable_alert_count` | `50` | Past so many alerts a trigger sends one message about all; `-1` is no limit |
| `plugins.alerting.input_timeout` | `30s` | How long a run waits for its search |

These are about [monitors that ask with PPL](#ask-with-ppl) (30.2.0):

| Setting | Default | What it does |
|---|---|---|
| `plugins.alerting.monitor.max_ppl_triggers` | `10` | How many triggers one may have, at most 10 |
| `plugins.alerting.ppl_query_max_execution_duration` | `30s` | How long a run waits for each query |
| `plugins.alerting.ppl_monitor_max_query_length` | `2000` | How many characters the query may have |
| `plugins.alerting.ppl_query_results_max_datarows` | `10000` | How many rows a run looks at |
| `plugins.alerting.ppl_query_results_max_size` | `3000` | How many characters of rows alerts and messages show |
| `plugins.alerting.notification_subject_source_max_length` | `1000` | How many characters the template of a subject may have, from 100 |
| `plugins.alerting.notification_message_source_max_length` | `3000` | The same for a message, from 1000 |

These are about messages:

| Setting | Default | What it does |
|---|---|---|
| `opensearch.notifications.core.http.host_deny_list` | none | Hosts and networks such as `10.0.0.0/8` that get no message, next to those of `notifications.host_deny_list` |
| `opensearch.notifications.core.http.connection_timeout` | `5000` | How many milliseconds a server has to take a connection |
| `opensearch.notifications.core.http.socket_timeout` | `50000` | How many milliseconds it has to answer |
| `opensearch.notifications.send_api.max_title_length`, `.max_text_length` | `99`, `16384` | The longest title and text of [a message of your own](../notifications/#send-a-message-of-your-own) (33.0.0) |
| `opensearch.notifications.core.email.size_limit` | `10000000` | The longest mail, at least 10000 |
| `opensearch.notifications.core.email.minimum_header_length` | `160` | What its headers count |
| `opensearch.notifications.core.allowed_config_types` | all seven | The types of channels that OpenSearch Dashboards offers |
| `opensearch.notifications.core.tooltip_support` | `true` | Whether it shows explanations |

## Who may do what

| Permission | Lets a user |
|---|---|
| `cluster:admin/opendistro/alerting/monitor/write` | Make and change monitors |
| `cluster:admin/opendistro/alerting/monitor/{get,search,delete}` | See, find and remove monitors |
| `cluster:admin/opendistro/alerting/monitor/execute` | Run one now |
| `cluster:admin/opendistro/alerting/alerts/{get,ack}` | See and acknowledge alerts |
| `cluster:admin/opensearch/alerting/findings/get` | See findings |
| `cluster:admin/opensearch/alerting/workflow/{write,get,execute,delete}` | Make, change, see, run and remove workflows |
| `cluster:admin/opensearch/alerting/workflow_alerts/get` | See the alerts of workflows |
| `cluster:admin/opendistro/alerting/chained_alerts/ack` | Acknowledge the alerts of workflows |
| `cluster:admin/opensearch/alerting/comments/{write,search,delete}` | Write, find and remove comments |

A monitor searches as the user who last wrote it, with the roles that user has at that moment, and they must be allowed to
search its indices. Fields and documents hidden from the user are hidden from the monitor. If you turn security on after
you made monitors, write them again.

### Monitors of a team

These permissions are about all monitors. To let each team see and change only its own, turn on the filter:

```sh
curl -X PUT localhost:9200/_cluster/settings -H 'content-type: application/json' \
  -d '{"persistent": {"plugins.alerting.filter_by_backend_roles": true}}'
```

A monitor then belongs to the backend roles of the user who made it, and so do its alerts, findings and comments. Say a user of the
team `web` opens a monitor of the team `shop`:

```json
{"type": "alerting_exception", "reason": "Do not have permissions to resource, monitor, with id, mk2Q…"}
```

- Users with the role `all_access` see everything. A user without backend roles sees nothing and gets a 403 for making a monitor.
- Somebody in both teams can share a monitor with one of them: `"rbac_roles": ["web"]` in the body. Without it, the monitor belongs to both.
- A monitor stays its team's, also when an administrator changes it.
- What was made while security was off belongs to nobody: only `all_access` sees it.

| `plugins.alerting.filter_by_backend_roles_access_strategy` | Opens a monitor to a user who has |
|---|---|
| `intersect` (default) | one of its backend roles |
| `all` | all of its backend roles |
| `exact` | the same backend roles as the monitor |

Searches and lists ask for one shared backend role, whatever the strategy is.

:::caution
Whoever may see alerts sees what is in their buckets, and whoever reads the channel sees the messages, whatever roles they
have. Do not put more into them than those people may know.
:::

## In a cluster

The cluster manager runs the monitors, and the next manager goes on with them. `GET /_plugins/_alerting/stats` says which
node it is and when each monitor last ran.

## Limits

- Destinations are not supported; they are refused.
- There can be 1000 monitors and 1000 workflows with 10 triggers each. Four run at once, and a search has 30 seconds.
- A monitor has at most 10,000 alerts. A run that would make more fails. A document-level run tells of the first 10,000 documents, and
  the next run goes on from there.
- A message has at most 1 MiB, and all messages of a run 16 MiB. One that is longer is not sent, and `_execute` shows why.
- All monitors together have at most 10 MiB.
- Runs that were missed while Edgewit was off are not made up for.
- An alert cannot tell you that Edgewit itself is down. Watch it from another machine too.
