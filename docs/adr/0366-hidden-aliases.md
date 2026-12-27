# 0366. Hidden aliases

Status: accepted. Spec §3 (aliases). Amends ADR 0014.

## Context

`is_hidden` keeps an alias out of wildcards, as `index.hidden` does for an index (ADR 0110). Tools use it for aliases that only they should reach.
Edgewit refused it in requests, templates and index policies.

## Decision

- **A wildcard passes over a hidden alias** unless `expand_wildcards` has `hidden`, or both start with a dot. This holds in every request that
  expands names, permission checks and exclusions included. Its full name reaches it.
- **`GET /_alias` and `_cat/aliases` show it**, with a wildcard too, and so does `GET /{wildcard}/_alias`.
- **It is hidden on all its indices or on none.** Anything else is OpenSearch's 500 `illegal_state_exception`, which names the indices.
- It is one optional key of an alias in the catalog. Data on disk does not change otherwise.

## Consequences

- **Documented divergences.** A setting that is no flag is a 400 in a create body, where OpenSearch leaves it out, as for `is_write_index`. A change
  that reaches nothing because the alias is hidden succeeds, where 3.10.1 answers `no such index [null]`.
- A node older than this one shows the alias to wildcards until it is upgraded.
