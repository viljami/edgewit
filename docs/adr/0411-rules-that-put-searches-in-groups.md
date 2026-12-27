# 0411: Rules that put searches in groups

- Date: 2026-12-27
- Changes: [ADR 0410](0410-groups-of-searches-with-limits.md)

## Context

A search is in a workload group when its request has the header `workloadGroupId`. Dashboards and most programs do not send
it. OpenSearch has rules for them: searches of these indices, or of these users, belong to this group. Edgewit had none of
the 5 requests under `_rules`.

## Decision

- **`edgewit-workload` keeps and matches the rules, without IO:** `rule` is one rule and what is wrong with it, `rules` all of
  them, `matching` the group of a search.
- **A rule has the attributes** `index_pattern`, and `principal` with `username` and `role`: up to 10 values each, with a `*` at
  the end at most. `workload_group` is the only feature that rules are for.
- **The rules are part of `<data_dir>/workload.json`** and change through the log of the cluster, like the groups. A change holds
  as soon as a node has it.
- **The header wins,** also when no group has its id. Without it, the rules are asked once, where the request arrives, and the
  node sends the id on with the parts of the search.
- **What the rules see of the indices** is the text of the request: `logs-*` is the value `logs-*`, whichever indices it finds.
  A search that names no index fits no rule. The pages of a scroll are in the group that fits the indices of the first request.
- **The match is OpenSearch's.** Each group gets a score for each attribute: 1 for the value itself, less for the start of it,
  the shorter the less, and a role counts for less than a name. A group must fit all attributes. The user decides first, then
  the indices; groups that fit equally well leave the search without one.
- **All rules are looked at for each search.** There are 500 at most, of short texts, so an index of them would save nothing
  that can be measured.
- **The searches of a `_msearch` on a single node run in one batch for each group**, so the limits of one group do not hold up
  or refuse the searches of another.

The expected answers were recorded from OpenSearch 3.10.1 with the plugin `workload-management` added, which its default
distribution lacks. That has only the 404 for features that no rules are for.

## Differences that stay

- OpenSearch keeps the rules in the index `.wlm_rules` and reads it every 5 seconds. Edgewit applies a rule at once, and there
  is no such index: before the first rule, changing or reading one by its id is the 404 of a rule that is not there, and
  deleting one answers `"acknowledged": false`.
- `wlm.rule.sync_refresh_interval_ms` does not exist.
- Rules are listed in the order of their ids, so no page skips one. OpenSearch sorts only from the second page on.
- Without security, nobody has a name: a rule with `principal` can be made and fits no search. OpenSearch without its security
  plugin refuses the attribute, and with the plugin turned off applies no rule at all.
- The refusal to remove a group that has rules lists their ids, where OpenSearch prints objects of Java.
- Errors of the parser have no line and column.
- SQL and PPL searches follow the rules too.

## Consequences

- A group that a rule names cannot be removed before the rule.
- Whoever may make rules decides which searches are limited: the actions are `cluster:admin/opensearch/rule/_create`,
  `_update`, `_delete` and `_get`.
