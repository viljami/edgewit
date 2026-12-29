# 0471: Limits that act by themselves

- Date: 2026-12-29
- Changes: [ADR 0056](0056-flood-stage-block.md), [ADR 0194](0194-notifications.md), [ADR 0444](0444-settings-that-limit-requests.md), [ADR 0446](0446-settings-of-sql-and-ppl.md)

## Context

OpenSearch protects a cluster in ways that Edgewit lacked: it makes no new index once every disk is nearly full, ends a query of PPL after five minutes, and can limit how many snapshots run at once.
Its notifications plugin also sends messages that a caller writes; Edgewit sent only its own.

## Decision

- **The cluster manager sets `cluster.blocks.create_index`** when every data node it measured is past the high watermark, and releases it once one is below it. As in OpenSearch it also releases a block that somebody
  set by hand, but not with `cluster.blocks.create_index.auto_release: false`. As with the flood stage, nothing is done with one data node or without the watermarks.
- **`plugins.ppl.query.timeout` (300s) ends a statement of PPL and of SQL,** as OpenSearch does despite the name. Its searches and what it computes stop. OpenSearch interrupts a thread, and the answer
  depends on where that thread was: a 500 `InterruptedException`, `TaskCancelledException` or `IllegalStateException`, or a 504. Edgewit always answers with a 504 `OpenSearchTimeoutException` and the text that
  OpenSearch has for it, `Query execution timed out after 5m`.
- **`snapshot.max_concurrent_operations` limits the snapshots that run in all repositories.** At the limit, creating, cloning and deleting are a 409 `concurrent_snapshot_execution_exception`. To count, a node
  reads the repositories, so it does that only once the setting is set: OpenSearch's default of 1,000 is shown, but not enforced.
- **`POST /_plugins/_notifications/feature/send/{id}`** sends a title and a text to a channel, with the plugin's limits (`send_api.max_title_length`, `max_text_length`), its errors and its permission. HTML and files are
  refused, as OpenSearch does by default; `send_api.allow_html_and_attachments: true` is a 400, because Edgewit's channels carry only text.

## Consequences

- A statement of more than five minutes fails, where it went on before, and a block set by hand in a cluster of several data nodes goes after 30 seconds. Both make a new major version.
- Clones and deletions run within their request and do not count as running. Two snapshots that begin in the same instant can both pass the limit.
- `cluster.routing.allocation.disk.reroute_interval` stays unknown: Edgewit allocates again whenever a disk crosses a watermark, and has no reroute to hold back.
