# 0463: The histories of alerting roll over

- Date: 2026-12-29
- Changes: [ADR 0195](0195-alerting.md), [ADR 0309](0309-alerts-about-single-documents.md), [ADR 0355](0355-comments-on-alerts.md)

## Context

Alerts that are over, findings and comments went to one index for each month. OpenSearch 3.10.1 writes each of the three to an index behind an alias,
rolls it over at 1,000 documents or 30 days, and has ten settings for that. Edgewit did not know them, so a configuration that sets one was refused, and
a monitor with many findings filled one index for a month.

## Decision

- **The same aliases, names and settings.** Documents go to `.opendistro-alerting-alert-history-write`, `.opensearch-alerting-finding-history-write` and
  `.opensearch-alerting-comments-history-write`. Behind each is an index named by the day it was made, `…-2026.12.29-1`.
- **Each history is looked at** when alerting starts, and then as often as its `…_rollover_period` says (12 hours). An index with
  `…_max_docs` documents (1,000) or the age `…_max_age` (30 days) gives way to a new one.
- **`alert_finding_enabled: false`** stops the rollover of findings, not the findings. That is what it does in OpenSearch.
- **`alert_history_max_docs` may be negative** as there: then every index is full.
- **Three old names** `opendistro.alerting.alert_history_{max_age, max_docs, rollover_period}` work too (ADR 0460).
- **One piece of code** rolls over these histories and that of index policies (ADR 0461).

## Upgrading

Nothing is moved. The indices of the months before stay, are searched with the new ones, and are deleted when they are old. If the index of the month was made
today, it gets the alias.

## Divergences

- **An index is kept for the retention period after the next one was made.** OpenSearch counts from when the index itself was made, so of 60 days an alert
  may get only 30. Edgewit has kept alerts for at least the whole period so far, and still does.
- **At most one new index a day** for each history, as for index policies. OpenSearch makes a second one on a busy day.
- **A comment outlives the index of its alert** until its own history is old. OpenSearch deletes both together.
- The detectors of security analytics still have an index for each month. They have settings of their own.

## Consequences

A node with few alerts has an index for 30 days instead of one for each month. One with more than 1,000 findings a day has up to 61 indices of findings, which
`alert_finding_max_docs` brings down.
