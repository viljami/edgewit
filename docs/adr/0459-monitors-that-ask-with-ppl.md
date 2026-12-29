# 0459: Monitors that ask with PPL

- Date: 2026-12-29

## Context

OpenSearch 3.10.1 has a fifth kind of monitor, `ppl_monitor`. Its input is a PPL query, and its triggers look at rows instead of at a search answer. Edgewit
has the four other kinds (ADR 0195, ADR 0309) and PPL (ADR 0331), and refused this one.

## Decision

- **The bodies, answers and error texts are OpenSearch's**, for the input `ppl_input` and the trigger `ppl_trigger`. A trigger of the type
  `number_of_results` compares how many rows the query finds; one of the type `custom` adds a `where` command to the query and fires when a row is left.
- **The queries run through `_plugins/_ppl`** with the permissions of who wrote the monitor, each with `| head` and the most rows that the settings allow. The
  monitor's own query runs only when a trigger counts its rows, and each `custom` trigger runs one of its own.
- **A monitor is checked when it is written**: `_plugins/_ppl/_explain` of each of these queries, as the user. An unknown index or field, or a query that
  cannot be read, is a 400 then.
- **An alert keeps the query and the rows that it is about** (`query`, `query_results`), renewed by each run until somebody acknowledges it. Messages read the
  rows as `ctx.ppl_query_results`. When the answer with the rows is longer than `ppl_query_results_max_size` signs, one row says so in their place.
- **Seven settings**, with OpenSearch's defaults: `plugins.alerting.monitor.max_ppl_triggers`, `.ppl_query_max_execution_duration`,
  `.ppl_monitor_max_query_length`, `.ppl_query_results_max_datarows`, `.ppl_query_results_max_size`, `.notification_subject_source_max_length` and
  `.notification_message_source_max_length`. The last two are about these monitors only, as in OpenSearch.
- **Every node needs the release that brings them**, because any node can become the cluster manager, which runs the monitors.

## Differences from OpenSearch

- `query_results` of an alert is kept but cannot be searched by its columns. OpenSearch maps the columns of every monitor into one index, where the same name
  with two types makes the alert of the second monitor fail.
- A workflow with such a monitor is refused when it is written. OpenSearch keeps it, and each of its runs fails with "Unsupported monitor type ppl_monitor".
- A `ppl_input` in a monitor of another kind is refused. OpenSearch keeps it.
- An error in `ctx.error` has no Java class before it.

## Consequences

Alert indices from before get the two new fields with the next alert. The text for two triggers with the same id changes to OpenSearch's.
