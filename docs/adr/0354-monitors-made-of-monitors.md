# 0354. Monitors made of monitors

Status: accepted. Spec §5 (`_plugins/_alerting`). Extends ADR 0195 and 0309.

## Context

Ten failed sign-ins are a typing mistake or an attack. A new administrator is a normal day or the end of one. Both within a
minute deserve a phone call. Two monitors send two messages, and somebody has to put them together at night.

OpenSearch has *workflows* for it, which Dashboards calls composite monitors. A workflow runs other monitors in order. Its triggers
look at which of them found something: `monitor[id=a] && monitor[id=b]`.

## Decision

**A workflow is a second kind of job beside monitors.** It is kept in `_alerting/monitors.json` under `workflows`, runs on the same
schedules from the same job, as the user who last wrote it, and counts towards the same limits: 10 triggers, four jobs at once, 10 MiB
for all definitions together. There can be 1000 of them.

**Its monitors are quiet in it.** What they find becomes alerts in the state `AUDIT`, which go straight into the history with the
workflow's id and send nothing. `monitors/alerts` leaves them out; `workflows/alerts?getAssociatedAlerts=true` shows them. With
`audit_delegate_monitor_alerts: false`, the monitors keep their own alerts and send their own messages, and the triggers of the
workflow never fire, as in OpenSearch.

**A workflow has its own positions** for each document-level monitor in it, under `<workflow>-<monitor>`. The same monitor may
also run by itself, or in another workflow, and none takes documents from the other. The positions start when the workflow is made, or when it gets
the monitor.

**A failing monitor does not stop the rest.** Its error is in the answer, it makes no alert, and it counts as having found nothing.

**A monitor can look at only what another found:** `chained_monitor_findings`. The documents of the earlier monitor become a filter for
the later one, for every kind that searches. When the earlier one found none, the later one finds none.

**Conditions are parsed when the workflow is saved,** with the parser of ADR 0309, and one that cannot be read is refused.

**A monitor in a workflow cannot be deleted,** and `deleteDelegateMonitors=true` deletes the monitors with the workflow unless another one
runs them. Both are OpenSearch's rules, checked while the metadata is locked.

**The alert indices of older versions get the new fields** at the first run that writes to them.

**It needs every node.** Writing a workflow is a 400 until every node runs Edgewit 23.5.0 or later.

## Differences from OpenSearch

- OpenSearch 3.10.1 ignores `chained_monitor_findings` for document-level monitors, and lets the others search everything when nothing was found.
  Its documentation promises the filter, and Edgewit keeps that promise.
- Only document-level monitors have findings to chain in Edgewit. In OpenSearch bucket-level monitors can have them too.
- A condition that cannot be read is a 400 when the workflow is written. OpenSearch saves it, and it fails at each run.
- The monitors API answers 404 for the id of a workflow, where OpenSearch fails with a 500.

## Alternatives

- **A trigger that searches the alerts index.** It needs no new kind, but each monitor would send its own message first, and two runs a minute
  apart would have to be matched by time.
- **Running the monitors at once.** It would be faster, but one that looks at another's findings has to wait, and OpenSearch's answers list
  them in order.
