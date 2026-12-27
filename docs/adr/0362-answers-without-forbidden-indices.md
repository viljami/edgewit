# 0362. Answers without the indices a user may not read

Status: accepted. Spec §6 (security). Amends ADR 0032.

## Context

A request that reaches an index its user may not read is refused as a whole. OpenSearch's security plugin does the same until `config.yml` says
`do_not_fail_on_forbidden: true`: then the request goes on with the permitted indices. OpenSearch Dashboards needs that when users see only some of the
indices that an index pattern matches. Edgewit logged that the setting has no effect.

## Decision

- **`config.dynamic.do_not_fail_on_forbidden`** in `config.yml` leaves the forbidden indices out, and names that are not there with them. When
  nothing permitted is left, the request is a 403. With **`do_not_fail_on_forbidden_empty`** too, it gets an empty answer.
- **It applies to OpenSearch's actions**: searches, counts, search templates, `_rank_eval`, `_field_caps`, opening a point in time,
  `_mapping/field`, `_search_shards`, `_resolve/index`, `_settings`, `_stats` and aliases, with their `_cat` forms. Each search of a `_msearch` is reduced
  on its own. Everything else is refused as before.
- **The request is rewritten before it runs**: its path gets the names of the permitted indices, so every endpoint and every node of a cluster
  reads the same ones, and the check of document- and field-level security comes after it. As in OpenSearch, an alias gives way to its
  permitted indices and its filter no longer applies: the user may read those indices without it anyway.
- **A search of a point in time** names no index and is not rewritten.
- **`dashboardsinfo`** says so in `not_fail_on_forbidden_enabled`, which OpenSearch Dashboards reads at sign-in.

## Checked

The answers to 64 requests of one role, recorded from OpenSearch 3.10.1 with the setting on, are what Edgewit answers, but for the differences below.

## Consequences

- The names must fit into a path of 65,534 bytes, about 2,000 names of 30 letters. A request that would need more is refused.
- Divergences:
  - In OpenSearch a permission on the name of an alias also lets a user read its indices by their own names. In Edgewit it counts for the alias only, so
    such an index is left out when the request is reduced.
  - `_cat/shards` shows the shards of the permitted indices; OpenSearch shows those of every index.
  - With `do_not_fail_on_forbidden_empty`, `_settings`, `_stats` and aliases of a forbidden index are empty. OpenSearch 3.10.1 clears the list of indices, which
    these requests read as every index.
  - `_plugins/_sql` and `_plugins/_ppl` are refused when one of their tables is forbidden.
