# 0513: Metrics of Prometheus in PPL

- Date: 2027-01-02
- Changes: [ADR 0402](0402-explanations-counts-and-settings-of-sql.md), which had no data sources

## Context

OpenSearch's SQL plugin reads other systems as data sources: Prometheus servers, and tables that Spark reads for it in AWS. An operator who keeps log lines in OpenSearch and measurements in Prometheus can ask for both in PPL, and can send PromQL
through OpenSearch. In Edgewit the list of data sources was always empty, and making one was an unknown path: two of the last requests of OpenSearch's specification that Edgewit did not answer.

## Decision

- **One connector: `prometheus`.** The others (`s3glue`, `security_lake`) start jobs in Amazon EMR, which has no place in one binary. They are refused by name.
- **`_plugins/_query/_datasources` makes, changes, lists and deletes sources** with OpenSearch's bodies, answers and errors. A source is kept in `<data_dir>/_ql/datasources.json`, readable by the owner only, and in a cluster in the metadata. Credentials
  are kept as those of ML connectors are (ADR 0341), so no master key has to be set, and they are never shown.
- **A metric is a table.** Its columns are its labels, `@timestamp` and `@value`. The conditions and the `stats` right after it become PromQL: bounds of `@timestamp`, labels that equal a text, and one of `avg`, `sum`, `min`, `max` and `count` by a span of
  time. Everything after them works on the rows, as it does after a search, so metrics can be joined with indices.
- **What PromQL cannot say is asked of the rows.** `job != 'north'`, `@value > 2`, `or` and `like` are a 500 in OpenSearch. In Edgewit they run on the rows that Prometheus gave. Before a `stats`, and for the time, they are a 400 with OpenSearch's text,
  because the rows would be the wrong ones.
- **`query_range(…)`, `query_exemplars(…)`, `information_schema.tables`, `describe` and `show datasources`** work as documented. OpenSearch 3.10.1 answers the two functions with an error unless Calcite is turned off.
- **`_plugins/_directquery`** sends PromQL as it is, reads the labels, metrics, rules, alerts and silences of Prometheus, of a ruler and of an Alertmanager, and writes rules and silences.
- **The server is asked with care.** Redirects are not followed, an answer may have 32 MB, and a request 60 seconds. `plugins.query.datasources.uri.hosts.denylist` is checked when a source is written and each time it is asked, on the addresses that the name
  has then. Link-local addresses, where clouds keep their credentials, are always denied. Other private addresses are allowed: that is where a Prometheus is.
- **Roles:** `allowedRoles` says who may ask a source. Without roles only administrators may. Reading a metric needs no permission on an index, because there is none.
- **A source comes before an index.** `source=prom.up` is the metric `up` when there is a source `prom`, and otherwise an index `prom.up`. So a new source can hide an index whose name starts with its name and a dot.

## Differences that stay

- Values of labels are escaped in PromQL. OpenSearch writes `job = 'a"b'` as it is, which changes the query.
- A direct query that fails says why under `error`. OpenSearch answers 200 with nothing.
- `NaN` is `null`. OpenSearch fails at writing it.
- A source that is turned off is a 400 in direct queries too. OpenSearch answers 200 with nothing.
- A `count` by a span has whole numbers. OpenSearch fails when Prometheus gives a fraction.
- An address that is no `http` or `https` URL is refused when the source is made, and so is one with a user name in it.
- A change of a source that another request changed meanwhile is a 409.
- `show datasources` and the list are in the order of the names.
- There is no index `.ql-datasources`.
- SQL reads no metrics. OpenSearch's does in part, through its older engine.

## Consequences

- `_directquery` is a name that a sidecar plugin cannot have any more, which makes this a major version.
- A query with a metric waits for another server. It counts toward `plugins.ppl.query.timeout` as any other does.
