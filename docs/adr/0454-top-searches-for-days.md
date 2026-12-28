# 0454: Top searches for days

- Date: 2026-12-28
- Changes: [ADR 0412](0412-the-top-searches.md)

## Context

A node kept the top searches of two windows in memory: 5 to 10 minutes, and nothing after a restart. Whoever looked in the morning for
what slowed the night down found nothing. OpenSearch writes them to an index for each day.

## Decision

- **`search.insights.top_queries.exporter.type: local_index` writes the top searches of a window once it has ended** to
  `top_queries-2026.12.28-19111`, with OpenSearch's name, mappings and fields, so dashboards made for it work. A search among the top
  ones of several metrics is one document, and `top_n_query` says for which.
- **Each node writes its own,** within 5 seconds after the end of a window, through the API of the cluster.
- **`GET /_insights/top_queries?from=…&to=…` reads them back** together with those in memory, up to 500, each once.
- **`exporter.delete_after_days` (7, 0 to 180) deletes old indices.** The manager looks each hour, and at once when the setting changes;
  0 deletes all. Only an index with the right name, number and mappings is one.
- **`debug` writes them to the log,** with the target `query_insights` at `debug`.
- **The default is `none`, where OpenSearch has `local_index`.** An index a day is work and disk that a small device should not get
  with an update. One setting turns it on.
- **`filter_by_mode` (ADR 0453) counts here too.** A user without backend roles finds nothing; OpenSearch 3.10.1 then leaves the
  filter out and shows them the searches of everybody.

## Left out

`exporter.remote.*`, which writes the same as files to a snapshot repository.

## Consequences

- The indices hold what people searched for. Whoever may read `top_queries-*` reads all of it, whatever `filter_by_mode` says.
- A node that stops loses the window that it is in.
