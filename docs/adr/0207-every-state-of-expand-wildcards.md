# 0207. Every state of `expand_wildcards`, and the index options everywhere

Status: accepted. Spec §4 (index paths). Changes ADR 0110.

## Context

A wildcard has three options in OpenSearch: `expand_wildcards` says whether it reaches open, closed and hidden indices,
`ignore_unavailable` leaves out names that are missing, and `allow_no_indices=false` refuses a wildcard that matches nothing.

Edgewit read `expand_wildcards` for hidden indices only. So `DELETE /logs-*?expand_wildcards=none` deleted every `logs-*` index,
and `expand_wildcards=closed` the open ones too; OpenSearch deletes none and only closed ones. `_close`, `_open`, `_block`,
`_recovery` and `_validate/query` took the other two options and did nothing with them, and 13 endpoints refused them.

## Decision

- **The states are written into the wildcard**, as ADR 0110 does for hidden indices with `**`. A run of 3 to 10 stars matches what
  one does, and its length says which of the three states it reaches (`catalog::States`). So the permission check, the handler and
  the other nodes still read one expression in one way.
- **`**` keeps its meaning**: open, closed and hidden, without a refusal when a search meets a closed index. The node uses it for
  what it does itself.
- **`GET /{index}`, `_mapping`, `_settings`, `_resolve/index` and `_cluster/state` show open indices** when a wildcard does not
  say more, as in OpenSearch. They showed closed ones too.
- **A search, a count, `_stats`, `_refresh`, `_flush` and `_forcemerge` that ask for closed indices are refused** with OpenSearch's
  words, unless `ignore_unavailable=true` leaves the closed ones out.
- **`*` and `_all` alone do not reach a hidden index by its alias**; beside another name they do. OpenSearch reads the two forms in
  different ways.
- **One function applies the other two options** (`index_options::available`), and each endpoint says whether a closed index is
  unavailable to it.

## Alternatives

A struct of options beside each expression: ADR 0110 has the reasons against it, and they hold.

## Checked

26 compat tests send 12 values of `expand_wildcards` to 15 endpoints that read and 8 values to 5 that change; 20 more send 11 forms of the
other two options to 20 endpoints. All are recorded from OpenSearch 3.10.1.

## Consequences

- **Breaking:** the wildcards of the five reads above leave closed indices out; add `expand_wildcards=open,closed` to see them.
  `expand_wildcards` with `closed`, `hidden` or `none` no longer reaches open indices.
- A client that writes three stars or more itself chooses states with them. It needs the same permissions.
- **Documented divergences:** `_recovery` never shows closed indices. `_validate/query` checks the open indices of an expression that
  names a closed one too, where OpenSearch checks none.
- During a rolling upgrade an older node reads three stars or more as `**`. Finish the upgrade before you delete with
  `expand_wildcards`.
