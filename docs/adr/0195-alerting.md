# 0195. Alerting

Status: accepted. Spec §5 (`_plugins/_alerting`). Builds on ADR 0194 (notification channels).

## Context

Somebody who watches logs wants to hear about a problem without looking. In OpenSearch that is the alerting plugin: a
*monitor* searches on a schedule, its *triggers* look at the result, an open trigger is an *alert*, and its *actions*
send messages. Dashboards has pages for it, and teams keep their monitors as JSON next to their index templates.

Edgewit has the parts: a search, jobs that one node runs for all (ISM, rollups, forwarding), the subset of Painless that
aggregations use, mustache templates from ingest pipelines, and channels.

## Decision

**The API is the plugin's.** Paths, bodies, answers, statuses and texts were taken from OpenSearch 3.10.1, by sending the
same requests to it. Three of its kinds of monitor are there: `query_level_monitor`, `bucket_level_monitor` and
`cluster_metrics_monitor`.

**The logic is a crate of its own,** `edgewit-alerting`: monitors, schedules, conditions, templates and the life of an
alert, as functions from a search's answer and the open alerts to messages and new alerts. It has no clock, no network and
no files. The server crate has the routes, the job and the searches.

**Conditions are a subset of Painless, checked when the monitor is saved** (until ADR 0498: all of Painless, checked when the monitor runs). `ctx.results[0].hits.total.value > 100`,
arithmetic, `&&`, `||`, `!`, `?:`, `if`, variables, `Math`, `size()`, `length`, `contains` and null checks run. Anything
else is a 400 that names the script. OpenSearch saves a script it cannot compile and the monitor fails at its first run;
a monitor that will never tell anybody is worse than one that is refused.

**Monitors are in a file, not in an index.** `_alerting/monitors.json` is part of the cluster's metadata, like ISM
policies and channels. A monitor holds the user it searches as. In an index, whoever may write there could make a monitor
search as somebody else.

**Alerts are in indices with OpenSearch's names,** so what reads them there reads them here: the open ones in
`.opendistro-alerting-alerts`, those that are over in `.opendistro-alerting-alert-history-<year>.<month>.01-1`. Both are
hidden. A month is deleted when its last alert is older than 60 days, which is how long OpenSearch keeps them.

**A monitor searches as the user who last wrote it,** with the roles that user has when it runs: a role that was taken
away no longer counts, and document- and field-level security and masking apply. Writing one needs the permission to
search its indices, so nobody can save a monitor they could not run. `_execute` runs as the caller. When security is
turned on later, monitors without a user do not run until they are written again.

**One node runs them,** the cluster manager. A new manager goes on with the stored alerts. Every second it looks for
monitors that are due, and runs at most four at once, so that a hundred monitors of the same minute do not take a small
machine from its other work. A search has 30 seconds. A run that is still going when the next is due is not
started twice, and periods that passed while no node ran are not made up for: a search over the last hour finds what
happened, and ten late messages about it help nobody.

**A failing search is an alert,** in the state `ERROR`, with its last ten errors, as in OpenSearch.

**What one monitor can take has limits.** Sections over a list, in one another, make a template of a few hundred bytes
write gigabytes. So a text ends after 1 MiB, the texts of a run after 16 MiB, and 100 sections can be open (50 before ADR 0220). A message that is
longer is not sent, and its action says why. All monitors together have at most 10 MiB, because the job reads them every
second. A monitor has at most 10,000 alerts: the run that would make more fails. With more than 50 buckets, a trigger
sends one message about all, which is OpenSearch's default for `plugins.alerting.max_actionable_alert_count`.

## Differences from OpenSearch

- Not there: `doc_level_monitor` and its findings (until ADR 0309), PPL monitors, composite monitors (workflows, until ADR 0354), comments on alerts (until ADR 0355), and
  destinations, which OpenSearch itself replaced with channels. They are refused.
- `cluster_metrics_monitor` asks `_cluster/health`, `_cluster/stats`, `_cluster/settings` or `_nodes/stats`, without
  `path_params`.
- Script `params` and `composite_agg_filter` (both until ADR 0498), and partials, delimiters and `url` in templates are refused.
- `monitors/_search` looks at the monitors in memory: `match_all`, `ids`, `term`, `terms`, `match`, `match_phrase`,
  `prefix`, `wildcard`, `exists`, `query_string`, `nested` and `bool`, with `sort`, `from` and `size`. No aggregations.
- A composite aggregation is read to its end, up to 10,000 buckets; more is an error of the run.
- There can be 1000 monitors with 10 triggers each. OpenSearch's limits are settings with these defaults.
- The limits on texts, open sections and the size of all monitors are Edgewit's.
- Alerts of a deleted monitor become `DELETED` within a few seconds, not at once.

## Alternatives

- **A sidecar** (ADR 0051). It would keep the server smaller, but be one more thing to install on every site, with its own
  user and its own state. Since 36.0.0 a sidecar cannot be named `_alerting`.
- **Grafana's alerting.** It works against Edgewit and stays the better choice for who runs Grafana. A small site often
  does not.
- **All of Painless.** A language runtime is a non-goal of the project; the conditions people write fit in the subset. (Edgewit has had one since ADR 0486.)
