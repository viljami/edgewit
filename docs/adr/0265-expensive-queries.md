# 0265. Expensive queries

Status: accepted. Spec §4.

## Context

`search.allow_expensive_queries: false` is OpenSearch's switch against queries that keep a node busy: those that read every word of a field, join documents or run a script. Edgewit refused the setting, though small devices need it most.

## Decision

- **The setting works as in OpenSearch 3.10.1**, on the whole cluster and without a restart. We sent the same 341 requests to both servers with the setting off.
- **One check before a query is compiled** (`search::expensive::check`). It refuses:
  - `prefix`, `wildcard`, `regexp`, `fuzzy` and `range` on words, that is `text`, `keyword`, `flat_object` and the types like them, also from `match` with `fuzziness`, `match_bool_prefix`, `span_multi`, `query_string` and `simple_query_string`;
  - `nested`, `has_child`, `has_parent` and `parent_id`;
  - `percolate` and `script_score`.
- **What has an index for it runs**: patterns on a `wildcard` field, a prefix that `index_prefixes` or `search_as_you_type` keeps, and a `constant_keyword`.
- **A lenient query leaves the refused part out**, as it does with every part that fails. `query_string` without `fields` is lenient, so `text:a*` finds nothing there.
- **`Context::allows_expensive` holds the setting** from the start of a search, so a test can turn it off for itself alone.
- **The query of a role is refused too.** A search of a user whose role has a wildcard fails, rather than showing too much.

## Where Edgewit differs

- A filter in an aggregation or in a sort answers 400 with the reason, where OpenSearch answers 500.
- An alias takes an expensive filter, and searches through it are refused. OpenSearch refuses the alias.
- `[* TO *]` in `query_string` finds the documents with the field, as `exists` does, where OpenSearch refuses it on words.
- An empty `prefix` on `search_as_you_type` is refused.
- `script_score` other than `knn_score` is refused by its own error, whatever the setting.
