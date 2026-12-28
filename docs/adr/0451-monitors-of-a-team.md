# 0451: Monitors of a team

- Date: 2026-12-28
- Changes: [ADR 0195](0195-alerting.md), [ADR 0354](0354-monitors-made-of-monitors.md), [ADR 0355](0355-comments-on-alerts.md)

## Context

Whoever may use the API of alerting could read, change and delete the monitors of everybody. OpenSearch keeps teams apart with
`plugins.alerting.filter_by_backend_roles`: a monitor belongs to the backend roles of the user who wrote it. Edgewit refused the setting.

## Decision

- **OpenSearch's two settings, defaults and texts.** `plugins.alerting.filter_by_backend_roles` (`false`) and `plugins.alerting.filter_by_backend_roles_access_strategy`: the user
  has one of the monitor's backend roles (`intersect`, the default), all of them (`all`), or exactly them (`exact`). Users with the role `all_access` see everything.
- **`rbac_roles` in the body of a monitor or workflow** says which backend roles share it, also while the setting is off. A user can name only their own, and take away only
  their own; `all_access` can name any, or none.
- **A monitor stays its team's** when somebody else changes it. So the backend roles that share it are kept apart from the user it searches as: the last writer,
  whose permissions count. The file has them as `owners`, only where they are not the writer's.
- **Alerts, findings and comments follow their monitor.** OpenSearch copies the backend roles into each alert; Edgewit asks the monitor that is there now, so a changed monitor
  takes its alerts along.
- **Lists ask for one shared backend role**, whatever the strategy says, as in OpenSearch.
- The rules are in `edgewit-security::teams`, for other plugins to use.

## Differences that stay

- Running a workflow and acknowledging its alerts need its backend roles too, and `findings/_search` shows only those of the user's monitors. OpenSearch checks none of the three.
- `monitors/_search` shows such a user the workflows of the team too. OpenSearch shows workflows only to `all_access` there, because its filter looks at a field of monitors.
- The alerts of a deleted monitor are shown to `all_access` only.
- A search of comments by such a user takes no `aggs` and no `suggest`: both can look past the query. OpenSearch answers them.
- `rbac_roles` that is no list of texts is a 400. OpenSearch answers a 500 with a `ClassCastException`, and takes numbers.
- Acknowledging alerts of a monitor that is not there is now a 500, `No monitor found with id [x]`, as in OpenSearch. Edgewit said that the alerts do not exist.

## Alternatives

- **Change the backend roles of the stored user**, as OpenSearch does. There a monitor runs with the roles stored with it. Edgewit finds a user's roles through the backend roles at each run, so a
  writer would search with the permissions of the team's other backend roles.
