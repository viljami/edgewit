# 0040. Document- and field-level security

Status: accepted. Spec §6.

## Context

Until 3.1, a role with `dls`, `fls` or `masked_fields` was refused at load and in the REST API (ADR 0032), so a
deployment that needs "each team sees its own documents" or "nobody but HR sees `salary`" could not use Edgewit's
roles for it. OpenSearch's security plugin applies them to every read of a restricted index:
<https://docs.opensearch.org/latest/security/access-control/document-level-security/> and
<https://docs.opensearch.org/latest/security/access-control/field-level-security/>.

## Decision

- **What a role states.** `dls` is a query, as JSON text, with OpenSearch's user variables (`${user.name}`,
  `${user_name}`, `${user.roles}`, `${attr.internal.<name>}`); each value is filled in escaped as the inside of a JSON
  string, so a user name with a quote cannot change the query's shape, and a variable without a value makes the query
  match nothing. `fls` lists fields to show (`title`) or, with `~`, fields to hide (`~ssn`), with `*` wildcards; one
  grant may not mix the two, and a pattern names a field and everything under it (`title` also names
  `title.keyword`). At load and in the API a `dls` that is not a JSON object is refused; a query that does not parse is
  refused when a search runs it (400). `masked_fields` stays refused.
- **Which grants count.** Every grant whose index patterns match the index or one of its aliases, whatever its actions.
  The `dls` queries are joined with OR, and a field is shown when any `fls` rule shows it. A grant without `dls` or
  `fls` does not lift another's restriction: OpenSearch's default, `plugins.security.dfm_empty_overrides_all: false`.
- **Documents.** The joined query is one more per-index filter of the search, beside an alias filter, so hits, totals,
  aggregations, `top_hits`, scroll pages and counts see only the documents it matches.
- **Fields.** A hidden field leaves the index's mappings for that search: a query, `exists`, sort, aggregation,
  `fields` or `docvalue_fields` on it finds an unmapped field, and `query_string` or `multi_match` over `*` does not
  reach it. It also leaves `_source` (hits, `top_hits`, highlights, gets), and `_field_caps` does not list it. The rule
  travels with the index's metadata in the search's targets (never stored), so every hit the search renders applies it.
- **Gets.** `GET /{index}/_doc/{id}` and `_mget` check the document against the query with a search of that one id, so
  a document the user may not read is `found: false`, and one that has to match a query is found once it is refreshed,
  as a search finds it.
- **Refused rather than answered in full**, with a 403 `security_exception` naming the request, for a user whose roles
  restrict the index: `_update` and `_bulk` updates (OpenSearch's own refusal, "Update is not supported when FLS or DLS
  or Fieldmasking is activated"), `_delete_by_query`, `_update_by_query`, creating or searching a point in time, and
  every other `indices:data/read/*` action that does not apply restrictions; for a user with any restriction,
  `_reindex` and every search or count in a cluster. A search of a restricted rollup index is a 400.

## Consequences

- Edgewit can now hold data for several teams in one index and show each only its part, with the roles written for
  OpenSearch working unchanged.
- The refusals are the next milestones: restrictions in a cluster's fan-out (the coordinating node would send them
  with the search), in `_reindex` and the by-query APIs, on point in time searches, and field masking.
- Writes stay open, as in OpenSearch: a user with write permissions can index documents its query hides. OpenSearch's
  `plugins.security.dls.write_blocked` is not offered.
- Rollup jobs and snapshots read whole indices as the system, as they did before; creating them needs permissions a
  restricted reader does not get from the read action groups.
